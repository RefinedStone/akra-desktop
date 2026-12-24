use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

use proc_macro2::{TokenStream, TokenTree};
use quote::ToTokens;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};

#[derive(Clone, Copy)]
struct BoundaryRule {
    name: &'static str,
    root: &'static str,
    forbidden_patterns: &'static [&'static str],
    /// What to change when the rule fails. Printed after the violations (plan 46 §7.2).
    fix: &'static str,
}

#[derive(Clone, Copy)]
struct AllowedCrateReferenceRule {
    name: &'static str,
    root: &'static str,
    allowed_prefixes: &'static [&'static str],
}

struct SourceLine {
    number: usize,
    text: String,
}

#[derive(Debug, Eq, PartialEq)]
struct CrateReference {
    line: usize,
    path: String,
}

struct BoundaryViolation {
    rule: &'static str,
    path: String,
    line: usize,
    pattern: &'static str,
    text: String,
}

struct TemporaryDebt {
    path: String,
    line: usize,
    pattern: &'static str,
    text: String,
    reason: &'static str,
}

#[derive(Clone, Copy)]
struct PatternDebtRule {
    path_suffix: &'static str,
    pattern: &'static str,
    reason: &'static str,
}

/// The application layer has its contracts in `akra-ports` and its services in `akra-services` (plan 50).
/// The root keeps only the reexports and the tests that also need an outer layer.
const APPLICATION_ROOTS: [&str; 3] = [
    "src/application",
    "crates/ports/src/application",
    "crates/services/src/application",
];

const HEXAGONAL_GUARDED_ROOTS: &[&str] = &[
    "crates/domain/src/domain",
    "crates/ports/src/application/port",
    "crates/services/src/application/service",
    // Only tests: `root_service_modules_hold_only_tests` guards it.
    "src/application/service",
    "src/core",
    "src/kernel_protocol",
    "src/kernel",
    "src/adapter/inbound",
    "crates/outbound/src/adapter/outbound",
    "src/composition",
];

/// The wire protocol was an inbound module (#3931). It still turns a client request into a Core command,
/// so it obeys the rules that keep clients away from host decisions.
const CLIENT_INGRESS_PATHS: &[&str] = &["src/adapter/inbound", "src/kernel_protocol"];

const PARALLEL_CONTROL_PLANE_BYPASS_DEBTS: &[PatternDebtRule] = &[
    PatternDebtRule {
        path_suffix: "crates/services/src/application/service/parallel_mode/control_plane/composition.rs",
        pattern: "pub fn parallel_mode_service(",
        reason: "composition still exposes the raw ParallelModeService, allowing callers to bypass the control-plane gate.",
    },
    PatternDebtRule {
        path_suffix: "crates/services/src/application/service/parallel_mode/control_plane/composition.rs",
        pattern: ".run_orchestrator_tick(",
        reason: "manual orchestrator ticks still call ParallelModeService directly instead of entering through a control-plane command.",
    },
    PatternDebtRule {
        path_suffix: "crates/services/src/application/service/parallel_mode/control_plane/controller.rs",
        pattern: ".has_actionable_queue_head(",
        reason: "controller still queries queue state while building a command instead of receiving all state through control-plane effects.",
    },
];

const CORE_APP_APPLICATION_CONTRACT_FORBIDDEN_PATTERNS: &[&str] = &[
    "crate::application::",
    "ConversationStreamEvent",
    "ManualPromptPreparationRequest",
    "ManualPromptPreparationResult",
    "ParallelTurnSlotLeaseHandoff",
    "PlanningRuntimeProjection",
    "PlanningTurnExecutionSnapshotCapture",
    "PostTurnEvaluationExecution",
    "PostTurnEvaluationRequest",
];

const CORE_RUNTIME_RAW_APPLICATION_SERVICE_FORBIDDEN_PATTERNS: &[&str] = &[
    "use crate::application::service::",
    "crate::application::service::",
    "StartupService",
    "SessionService",
    "ConversationService",
    "PlanningServices",
    "PlanningRuntimeUseCases",
    "ParallelModeTurnService",
    "ManualPromptPreparationService",
    "PostTurnEvaluationService",
    "ParallelTurnStreamLaunchRequest",
    "PlanningTurnExecutionSnapshotCaptureRequest",
    ".run_checks(",
    ".load_session_catalog(",
    ".load_snapshot(",
    ".prepare_stream_launch(",
    ".capture_execution_snapshot(",
    ".start_stream(",
    ".prepare(",
    ".evaluate_with_timeout(",
];

#[test]
fn domain_layer_has_no_application_core_or_adapter_dependencies() {
    // Static guard: dependency direction is a source graph property, not a runtime behavior.
    assert_no_forbidden_references(BoundaryRule {
        name: "domain must stay independent from application, core, and adapters",
        root: "crates/domain/src/domain",
        fix: "move the code that needs an outer layer into crates/services/src/application/service, or pass the value into the domain as a domain type",
        forbidden_patterns: &["crate::application::", "crate::core::", "crate::adapter::"],
    });
}

#[test]
fn root_names_the_layer_crates_only_through_its_reexports() {
    // Other rules match `crate::domain::` and `crate::subprocess::` paths. A direct crate path would escape them.
    let root = repo_root();
    for (package, reexports) in [
        ("akra_domain", &["src/lib.rs"][..]),
        (
            "akra_platform",
            &[
                "src/git_subprocess.rs",
                "src/lib.rs",
                "src/runtime_roots.rs",
                "src/test_utils.rs",
            ],
        ),
        (
            "akra_ports",
            &["src/application/mod.rs", "src/test_utils.rs"],
        ),
        ("akra_outbound", &["src/adapter/outbound/mod.rs"]),
        (
            "akra_services",
            &["src/application/service/mod.rs", "src/test_utils.rs"],
        ),
    ] {
        let direct = rust_files_under(&root.join("src"))
            .into_iter()
            .filter(|path| {
                fs::read_to_string(path)
                    .unwrap_or_else(|error| panic!("failed to read {}: {error}", path.display()))
                    .contains(package)
            })
            .map(|path| relative_path(&root, &path))
            .collect::<Vec<_>>();
        assert_eq!(direct, reexports, "use the `crate::` path instead");
    }
}

#[test]
fn layer_crates_name_each_other_only_through_their_reexports() {
    // The infrastructure rules match `crate::subprocess::` paths. `akra_platform::subprocess::` would escape them.
    let root = repo_root();
    for (sources, reexports) in [
        (
            "crates/outbound/src",
            &[
                "crates/outbound/src/git_subprocess.rs",
                "crates/outbound/src/lib.rs",
            ][..],
        ),
        (
            "crates/services/src",
            &[
                "crates/services/src/application/mod.rs",
                "crates/services/src/lib.rs",
            ],
        ),
    ] {
        let direct = rust_files_under(&root.join(sources))
            .into_iter()
            .filter(|path| !is_test_only_path(path))
            .filter(|path| {
                let source = fs::read_to_string(path)
                    .unwrap_or_else(|error| panic!("failed to read {}: {error}", path.display()));
                ["akra_domain", "akra_platform", "akra_ports"]
                    .iter()
                    .any(|package| source.contains(package))
            })
            .map(|path| relative_path(&root, &path))
            .collect::<Vec<_>>();
        assert_eq!(direct, reexports, "use the `crate::` path instead");
    }
}

#[test]
fn only_the_parallel_service_uses_the_slot_pool() {
    // The pool functions are `pub` for the tests that stay in the root. They write leases and clean slots, so the
    // product code of the root must go through `ParallelModeService`.
    assert_no_forbidden_references_in_paths(
        "the root must use the slot pool only through ParallelModeService",
        &["src/adapter", "src/composition", "src/core", "src/kernel"],
        &["crate::application::service::parallel_mode::pool"],
    );
}

#[test]
fn domain_layer_has_no_runtime_ui_or_io_dependencies() {
    // Static guard: pure domain code must not gain runtime/framework imports even if behavior tests still pass.
    assert_no_forbidden_references(BoundaryRule {
        name: "domain must stay pure from runtime, UI, and IO infrastructure",
        root: "crates/domain/src/domain",
        fix: "do the IO or runtime work in an application service or adapter and pass its result into the domain",
        forbidden_patterns: &[
            "std::thread",
            "std::sync::mpsc",
            "tokio::",
            "ratatui",
            "crossterm",
            "std::fs",
            "std::process",
            "Command::new",
        ],
    });
}

const GOAL_HEADLESS_PATHS: &[&str] = &[
    "crates/domain/src/domain/goal_orchestration",
    "crates/ports/src/application/port/outbound/goal_orchestration_port.rs",
    "crates/services/src/application/service/goal_orchestration.rs",
    "crates/domain/src/domain/goal.rs",
    "crates/domain/src/domain/goal",
    "crates/ports/src/application/port/outbound/goal_port.rs",
    "crates/services/src/application/service/goals.rs",
    "crates/services/src/application/service/goals",
];

#[test]
fn goal_orchestration_contract_is_headless_and_has_no_backend_dependencies() {
    assert_no_forbidden_references_in_paths(
        "goal execution decisions and ports must not depend on a runtime or provider",
        GOAL_HEADLESS_PATHS,
        &[
            "crate::adapter::",
            "crate::composition::",
            "crate::configuration::",
            "crate::core::",
            "chatgpt_shim",
            "ChatPageDriverPort",
            "std::fs",
            "std::process",
            "std::thread",
            "SystemTime",
            "tokio::",
            "reqwest::",
            "rusqlite::",
        ],
    );
}

#[test]
fn goal_execution_guard_rejects_indirect_runtime_dependencies() {
    for forbidden in [
        "use std::{fs as disk, collections::HashMap};",
        r#"use std::{self as platform, collections::HashMap}; fn effect() { let _ = platform::fs::read("fixture"); }"#,
        "use std as platform; fn effect() { platform::process::Command::new(\"git\"); }",
        "use crate::{adapter::outbound::db::goal_store::SqliteGoals as Store};",
        "use super::super::super::super::composition::production;",
        "use crate::private_sqlite as journal;",
        "use crate as root; type Client = root::adapter::inbound::gateway::Delegations;",
        "use crate::core as runtime;",
        "use reqwest as client;",
        "use std::time::SystemTime as Clock;",
    ] {
        assert!(
            !goal_execution_dependency_violations(forbidden).is_empty(),
            "runtime dependency escaped the Goal boundary: {forbidden}"
        );
    }
    for allowed in [
        "use crate::application::port::outbound::goal_port::{GoalExecutorPort, GoalStorePort};",
        "use super::reconciliation; use core::fmt; use std::time::Duration;",
        "use std::{self as platform, collections::HashMap}; type Span = platform::time::Duration;",
        "#[cfg(test)] mod tests { use std::thread; }",
        "fn describe() { let _ = \"crate::adapter::outbound\"; }",
    ] {
        assert!(
            goal_execution_dependency_violations(allowed).is_empty(),
            "safe Goal dependency was rejected: {allowed}"
        );
    }
}

fn goal_execution_dependency_violations(source: &str) -> Vec<String> {
    rust_semantic_references(source)
        .paths
        .into_iter()
        .filter(|path| {
            let mut segments = path.split("::");
            let internal = matches!(
                segments.next(),
                Some("crate" | "self" | "super" | "akra_ade")
            ) && segments
                .find(|segment| *segment != "super")
                .is_some_and(|root| {
                    matches!(
                        root,
                        "adapter"
                            | "composition"
                            | "configuration"
                            | "core"
                            | "private_sqlite"
                            | "private_fs"
                            | "subprocess"
                    )
                });
            internal
                || semantic_path_is_forbidden(
                    path,
                    &[
                        "std::fs",
                        "std::process",
                        "std::thread",
                        "tokio",
                        "reqwest",
                        "rusqlite",
                    ],
                    &["chatgpt_shim", "ChatPageDriverPort", "SystemTime"],
                )
        })
        .collect()
}

// Cover the service that actually reserves and observes attempts, not just the Plan 40 facade.
// Keep the existing source guard as well: AST paths alone cannot see into arbitrary macros.
#[test]
fn goal_execution_and_policy_share_the_headless_dependency_boundary() {
    let root = repo_root();
    for scope in GOAL_HEADLESS_PATHS {
        let files = rust_files_for_path(&root.join(scope))
            .into_iter()
            .filter(|path| !is_test_only_path(path.strip_prefix(&root).unwrap()))
            .collect::<Vec<_>>();
        assert!(!files.is_empty(), "missing production Goal scope: {scope}");
        for path in files {
            let source = fs::read_to_string(&path).unwrap();
            let violations = goal_execution_dependency_violations(&source);
            assert!(
                violations.is_empty(),
                "{}: {violations:?}",
                relative_path(&root, &path)
            );
        }
    }
}

#[test]
fn application_layer_has_no_concrete_adapter_dependencies() {
    // Static guard: application may depend on ports, but concrete adapter imports are architectural leaks.
    for root in APPLICATION_ROOTS {
        assert_no_forbidden_references(BoundaryRule {
            name: "application must depend on ports and domain, not concrete adapters",
            root,
            fix: "use a port trait under crates/ports/src/application/port, implement it in src/adapter, and connect the two in src/composition",
            forbidden_patterns: &["crate::adapter::"],
        });
    }
}

#[test]
fn startup_service_expresses_local_environment_effects_through_its_outbound_port() {
    assert_no_forbidden_references_in_paths(
        "startup service must express filesystem, process, and environment effects through its outbound port",
        &["crates/services/src/application/service/startup_service.rs"],
        &[
            "crate::git_execution_guard",
            "crate::git_subprocess",
            "crate::private_fs",
            "crate::process_liveness",
            "crate::subprocess",
            "crate::trusted_executable",
            "std::fs",
            "std::process",
            "std::env",
            "Command::new",
            "File::",
            "OpenOptions",
        ],
    );

    let port =
        fs::read_to_string("crates/ports/src/application/port/outbound/startup_probe_port.rs")
            .expect("startup probe port should load");
    let adapter = fs::read_to_string("crates/outbound/src/adapter/outbound/app_server/mod.rs")
        .expect("app-server adapter should load");
    assert!(port.contains("fn load_local_startup_prerequisites("));
    assert!(adapter.contains("fn load_local_startup_prerequisites("));
}

#[test]
fn application_services_have_no_direct_infrastructure_io() {
    assert_no_forbidden_references(BoundaryRule {
        name: "application services must express filesystem, process, environment, and Git effects through outbound ports",
        root: "crates/services/src/application/service",
        fix: "add or use an outbound port under crates/ports/src/application/port/outbound for the effect and implement it in crates/outbound/src/adapter/outbound",
        forbidden_patterns: &[
            "crate::git_execution_guard",
            "crate::git_subprocess",
            "crate::private_fs",
            "crate::process_liveness",
            "crate::subprocess",
            "crate::trusted_executable",
            "std::fs",
            "std::process",
            "std::env",
            "Command::new",
            "File::",
            "OpenOptions",
            ".exists()",
            ".try_exists()",
            ".canonicalize()",
            ".metadata()",
            ".symlink_metadata()",
            ".is_file()",
            ".is_dir()",
        ],
    });
}

#[test]
fn hexagonal_boundary_guards_cover_at_least_ninety_percent_of_rust_sources() {
    let repo_root = repo_root();
    let all_sources = product_sources(&repo_root);
    let guarded_sources = HEXAGONAL_GUARDED_ROOTS
        .iter()
        .flat_map(|root| rust_files_under(&repo_root.join(root)))
        .collect::<HashSet<_>>();

    assert!(!all_sources.is_empty(), "src must contain Rust sources");
    assert!(
        guarded_sources.len() * 100 >= all_sources.len() * 90,
        "hexagonal boundary guards cover only {}/{} Rust sources ({:.1}%); expected at least 90%",
        guarded_sources.len(),
        all_sources.len(),
        guarded_sources.len() as f64 * 100.0 / all_sources.len() as f64,
    );
}

#[test]
fn application_ports_do_not_depend_on_service_implementations_or_outer_layers() {
    assert_no_forbidden_references(BoundaryRule {
        name: "application ports must own contracts without depending on implementations or outer layers",
        root: "crates/ports/src/application/port",
        fix: "keep only the trait and its request, response, and error types in the port; move the implementation into an adapter",
        forbidden_patterns: &[
            "crate::application::service::",
            "crate::adapter::",
            "crate::composition::",
            "crate::core::",
        ],
    });
}

#[test]
fn layer_crate_sources_with_their_tests_do_not_look_outward() {
    // 위 규칙은 시험을 보지 않는다. 다른 crate 의 시험도 바깥 계층을 쓸 수 없으므로 시험까지 읽는다.
    const OUTSIDE_PORTS: &[&str] = &[
        "crate::application::service",
        "crate::adapter",
        "crate::composition",
        "crate::core",
    ];
    const OUTSIDE_PLATFORM: &[&str] = &[
        "crate::application",
        "crate::adapter",
        "crate::composition",
        "crate::core",
    ];
    const OUTSIDE_SERVICES: &[&str] = &["crate::adapter", "crate::composition", "crate::core"];
    let repo_root = repo_root();
    let mut sources = rust_files_under(&repo_root.join("crates/ports/src/application/port"))
        .into_iter()
        .map(|path| (path, OUTSIDE_PORTS))
        .collect::<Vec<_>>();
    let platform = rust_files_under(&repo_root.join("crates/platform/src"));
    assert!(!platform.is_empty(), "missing platform sources");
    sources.extend(platform.into_iter().map(|path| (path, OUTSIDE_PLATFORM)));
    let services = rust_files_under(&repo_root.join("crates/services/src"));
    assert!(!services.is_empty(), "missing service sources");
    sources.extend(services.into_iter().map(|path| (path, OUTSIDE_SERVICES)));
    let mut violations = Vec::new();
    for (path, outside) in sources {
        let source = fs::read_to_string(&path).expect("rust source should load");
        for reference in rust_semantic_references_including_tests(&source).paths {
            if outside
                .iter()
                .any(|layer| reference == *layer || reference.starts_with(&format!("{layer}::")))
            {
                violations.push(format!("{}: {reference}", relative_path(&repo_root, &path)));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "platform, port, and service modules, including their tests, must not use outer layers:\n{}",
        violations.join("\n")
    );
}

#[test]
fn outbound_adapters_implement_outbound_ports_without_service_dependencies() {
    assert_no_forbidden_references(BoundaryRule {
        name: "outbound adapters must implement outbound ports without importing application services",
        root: "crates/outbound/src/adapter/outbound",
        fix: "implement the outbound port trait only; src/composition passes the adapter to the service",
        forbidden_patterns: &[
            "crate::application::service::",
            "crate::application::port::inbound::",
        ],
    });
}

/// Outbound ports that an application service implements. An adapter that calls one of these enters the application
/// through its back door: the adapter, not the host, then decides when the use case runs (#3927).
/// These ask one question or keep one permission. Remove a line when its port goes; do not add a use case here.
const OUTBOUND_PORTS_OF_SERVICES: &[&str] = &[
    "EvidenceVaultRestorePort",
    "ExternalResourceVersionPort",
    "GoalTurnGuardPort",
    "IssueSourcePort",
    "McpWriteApprovalPort",
    "ParallelAgentWorkerStartAuthorization",
    "PrValidationRemediationPort",
    "ProviderCredentialMigrationPort",
    "ProviderCredentialMutationPort",
    "ProviderCredentialReadPort",
    "ProviderLinkPort",
    "ProviderMutationAuthorizationPort",
    "ProviderMutationSendGuardPort",
];

#[test]
fn services_implement_no_new_outbound_port() {
    let root = repo_root();
    let outbound: HashSet<String> =
        rust_files_under(&root.join("crates/ports/src/application/port/outbound"))
            .iter()
            .flat_map(|path| public_traits(&fs::read_to_string(path).expect("port source")))
            .collect();
    assert!(
        outbound.contains("GoalTurnGuardPort"),
        "the port scan is empty"
    );

    let services = root.join("crates/services/src/application/service");
    let mut implemented: Vec<String> = rust_files_under(&services)
        .iter()
        .filter(|path| !is_test_only_path(path))
        .flat_map(|path| production_trait_impls(&fs::read_to_string(path).expect("service source")))
        .filter(|name| outbound.contains(name))
        .collect();
    implemented.sort();
    implemented.dedup();
    assert_eq!(
        implemented, OUTBOUND_PORTS_OF_SERVICES,
        "a service implements an outbound port. Give the use case an inbound port and let its host call the \
         adapter; see GoalHostPort and GoalExecutionPort"
    );
}

fn public_traits(source: &str) -> Vec<String> {
    parse_architecture_source(source)
        .items
        .into_iter()
        .filter_map(|item| match item {
            syn::Item::Trait(item) if matches!(item.vis, syn::Visibility::Public(_)) => {
                Some(item.ident.to_string())
            }
            _ => None,
        })
        .collect()
}

/// The last path segment of each trait that product code implements.
fn production_trait_impls(source: &str) -> Vec<String> {
    #[derive(Default)]
    struct TraitImpls(Vec<(usize, String)>);
    impl<'ast> Visit<'ast> for TraitImpls {
        fn visit_item_impl(&mut self, item: &'ast syn::ItemImpl) {
            if let Some((_, path, _)) = &item.trait_
                && let Some(name) = path.segments.last()
            {
                self.0
                    .push((path.span().start().line, name.ident.to_string()));
            }
            visit::visit_item_impl(self, item);
        }
    }
    let syntax = parse_architecture_source(source);
    let mut impls = TraitImpls::default();
    impls.visit_file(&syntax);
    let product: HashSet<usize> = production_lines_in_syntax(source, &syntax)
        .iter()
        .map(|line| line.number)
        .collect();
    impls
        .0
        .into_iter()
        .filter(|(line, _)| product.contains(line))
        .map(|(_, name)| name)
        .collect()
}

#[test]
fn the_service_port_scan_reads_product_impls_only() {
    let source = "impl a::GoalTurnGuardPort for Service {}\nimpl Service {}\n\
        #[cfg(test)]\nmod tests {\n    impl FakePort for Fake {}\n}\n";
    assert_eq!(production_trait_impls(source), ["GoalTurnGuardPort"]);
}

#[test]
fn root_outbound_modules_hold_only_tests() {
    // The rules above read `crates/outbound`. Product code in the root module would escape them.
    assert_root_module_holds_only_tests(
        "src/adapter/outbound",
        "pub use akra_outbound::adapter::outbound::*;",
        "crates/outbound",
    );
}

#[test]
fn root_service_modules_hold_only_tests() {
    // The service rules read `crates/services`. Product code in the root module would escape them.
    assert_root_module_holds_only_tests(
        "src/application/service",
        "pub use akra_services::application::service::*;",
        "crates/services",
    );
}

fn assert_root_module_holds_only_tests(module: &str, reexport: &str, package: &str) {
    let repo_root = repo_root();
    let module = repo_root.join(module);
    let entry = module.join("mod.rs");
    let source = fs::read_to_string(&entry).expect("root module should load");
    let product = production_lines(&source)
        .iter()
        .map(|line| line.text.trim().to_string())
        .filter(|line| !line.is_empty() && !line.starts_with("//"))
        .collect::<Vec<_>>();
    assert_eq!(product, [reexport]);
    let other = rust_files_under(&module)
        .into_iter()
        .filter(|path| *path != entry && !is_test_only_path(path))
        .map(|path| relative_path(&repo_root, &path))
        .collect::<Vec<_>>();
    assert!(
        other.is_empty(),
        "move product code to {package}: {other:?}"
    );
}

#[test]
fn test_support_modules_stay_out_of_product_builds() {
    // `is_test_only_path` skips these files, so a declaration without the gate would hide product code from the rules.
    struct Declarations {
        ungated: Vec<usize>,
    }
    impl<'ast> Visit<'ast> for Declarations {
        fn visit_item_mod(&mut self, module: &'ast syn::ItemMod) {
            let gated = module.attrs.iter().any(|attribute| {
                let tokens = attribute.meta.to_token_stream().to_string();
                [
                    r#"cfg(test)"#,
                    r#"cfg(any(test,feature="test-support"))"#,
                    r#"cfg(all(unix,any(test,feature="test-support")))"#,
                    r#"cfg(all(any(test,feature="test-support"),any(unix,windows)))"#,
                ]
                .contains(&tokens.replace(' ', "").as_str())
            });
            if gated {
                return;
            }
            if module.ident == "test_support" {
                self.ungated.push(module.ident.span().start().line);
            }
            visit::visit_item_mod(self, module);
        }
    }
    let repo_root = repo_root();
    let mut ungated = Vec::new();
    for path in product_sources(&repo_root) {
        if is_test_only_path(&path) {
            continue;
        }
        let source = fs::read_to_string(&path).expect("rust source should load");
        let mut declarations = Declarations {
            ungated: Vec::new(),
        };
        declarations.visit_file(&parse_architecture_source(&source));
        for line in declarations.ungated {
            ungated.push(format!("{}:{line}", relative_path(&repo_root, &path)));
        }
    }
    assert!(
        ungated.is_empty(),
        "gate the module with any(test, feature = \"test-support\"): {ungated:?}"
    );
}

#[path = "architecture_boundaries/gateway_surfaces.rs"]
mod gateway_surfaces;

#[test]
fn web_execution_stays_outside_kernel_and_domain() {
    assert_no_forbidden_references_in_paths(
        "kernel, domain, and application use ports for direct browser execution",
        &[
            "src/core",
            "crates/domain/src/domain",
            "crates/ports/src/application",
            "crates/services/src/application",
            "src/application",
        ],
        &[
            "electron::",
            "chromiumoxide::",
            "headless_chrome::",
            "playwright::",
            "CdpPort",
        ],
    );
}

#[test]
fn only_composition_imports_the_chatgpt_shim_host() {
    // plan 37 §9: the PoC shim host is one removable unit. Only its registration in composition may name it,
    // so removing the setting, the registration, and the module removes the whole PoC from Rust.
    let repo_root = repo_root();
    // The root folder holds only the shim tests that need services (`root_outbound_modules_hold_only_tests`).
    let shim_modules = [
        "crates/outbound/src/adapter/outbound/chatgpt_shim",
        "src/adapter/outbound/chatgpt_shim",
    ];
    let mut violations = Vec::new();
    for path in product_sources(&repo_root) {
        let relative_path = relative_path(&repo_root, &path);
        if relative_path.starts_with("src/composition/")
            || shim_modules
                .iter()
                .any(|module| relative_path.starts_with(module))
        {
            continue;
        }
        let source = fs::read_to_string(&path).unwrap_or_else(|error| {
            panic!("failed to read {}: {error}", path.display());
        });
        for line in production_lines(&source) {
            if line.text.contains("chatgpt_shim::") || line.text.contains("ChatgptShim") {
                violations.push(BoundaryViolation {
                    rule: "only composition may import the ChatGPT PoC shim host",
                    path: relative_path.clone(),
                    line: line.number,
                    pattern: "chatgpt_shim",
                    text: line.text.trim().to_string(),
                });
            }
        }
    }
    assert!(
        violations.is_empty(),
        "architecture boundary violations:
{}",
        format_violations(&violations)
    );
}

#[test]
fn issue_publish_goes_only_through_the_publish_intent_journal() {
    // 실사용 게시는 게시 의도를 기록하는 서비스로만 한다 (#2424). composition 은 기록 없는 게시 서비스를 만들지 않는다.
    assert_no_forbidden_references_in_paths(
        "composition, core, and inbound adapters must not reach the unjournaled issue publish service",
        &[
            "src/composition",
            "src/core",
            "src/kernel",
            "src/adapter/inbound",
            "src/kernel_protocol",
        ],
        &["issue_publish::", "IssuePublishService"],
    );
    // 쓰기 포트를 조립하는 곳은 composition 뿐이다 (#2426). 게시 명령은 `issue_draft_port` 로 들어온다.
    assert_no_forbidden_references_in_paths(
        "core and inbound adapters must not reach the issue update contract",
        &["src/core", "src/adapter/inbound", "src/kernel_protocol"],
        &[
            "issue_update_port",
            "IssueUpdatePort",
            "GithubIssueUpdateAdapter",
            "issue_create_port",
            "IssueCreatePort",
            "GithubIssueCreateAdapter",
            "IssueCreationService",
            "issue_publish",
        ],
    );
}

// 이슈 자동화는 장부만 떼어내어 다른 실행기와 연결할 수 있어야 한다 (#2536).
const ISSUE_AUTOMATION_BOUNDARY_PATHS: &[&str] = &[
    "crates/domain/src/domain/issue_automation",
    "crates/services/src/application/service/issue_automation",
    "crates/services/src/application/service/issue_automation_policy.rs",
    "crates/services/src/application/service/issue_automation_policy",
    "crates/ports/src/application/port/inbound/issue_automation_policy_query_port.rs",
    "crates/ports/src/application/port/outbound/issue_automation_policy_source_port.rs",
    "crates/outbound/src/adapter/outbound/filesystem/issue_automation_policy.rs",
    "crates/outbound/src/adapter/outbound/filesystem/issue_automation_policy",
    "crates/services/src/application/service/issue_collection.rs",
    "crates/services/src/application/service/issue_collection",
    "crates/services/src/application/service/issue_triage.rs",
    "crates/services/src/application/service/issue_triage",
    "crates/services/src/application/service/issue_coordinator.rs",
    "crates/services/src/application/service/issue_coordinator",
    "crates/ports/src/application/port/outbound/issue_work_execution_port.rs",
    "crates/services/src/application/service/issue_decision.rs",
    "crates/services/src/application/service/issue_decision",
    "crates/ports/src/application/port/outbound/issue_collection_origin_port.rs",
    "crates/outbound/src/adapter/outbound/git/issue_origin.rs",
    "crates/ports/src/application/port/outbound/issue_automation_store_port.rs",
    "crates/ports/src/application/port/outbound/issue_source_port.rs",
    "crates/ports/src/application/port/outbound/issue_creation_provenance_port.rs",
    "crates/ports/src/application/port/inbound/issue_form_install_port.rs",
    "crates/ports/src/application/port/outbound/issue_form_repository_port.rs",
    "crates/services/src/application/service/issue_form_install.rs",
    "crates/services/src/application/service/issue_form_install",
    "crates/outbound/src/adapter/outbound/git/issue_form_repository.rs",
    "crates/outbound/src/adapter/outbound/git/issue_form_repository",
    "crates/services/src/application/service/issue_source_provenance.rs",
    "crates/services/src/application/service/issue_source_provenance",
    "crates/outbound/src/adapter/outbound/github/issue_source.rs",
    "crates/outbound/src/adapter/outbound/github/issue_source",
    "crates/outbound/src/adapter/outbound/db/sqlite_issue_automation_store.rs",
    "crates/outbound/src/adapter/outbound/db/sqlite_issue_automation_store",
];

fn issue_automation_dependency_violations(source: &str) -> Vec<String> {
    rust_semantic_references(source)
        .paths
        .into_iter()
        .filter(|path| {
            let forbidden = semantic_path_is_forbidden(
                path,
                &[
                    "crate::core",
                    "crate::domain::planning",
                    "crate::domain::parallel_mode",
                    "crate::domain::parallel_agent_profile",
                    "crate::application::port::outbound::issue_snapshot_port",
                    "crate::application::port::outbound::evidence_vault_port",
                ],
                &[
                    "planning",
                    "parallel",
                    "Planning",
                    "Parallel",
                    "IssueRawFields",
                    "IssueSnapshotResponse",
                    "VaultPlaintext",
                    "VaultKey",
                    "VaultRecordKey",
                ],
            );
            // std/core의 순수 값 타입은 허용하고, 상대 경로로 Akra core에 들어가는 우회만 막는다.
            let mut segments = path.split("::");
            let relative_core = matches!(segments.next(), Some("crate" | "self" | "super"))
                && segments.any(|segment| segment == "core");
            forbidden || relative_core
        })
        .collect()
}

fn issue_automation_untyped_contract_payloads(source: &str) -> Vec<String> {
    rust_semantic_references(source)
        .paths
        .into_iter()
        .filter(|path| semantic_path_is_forbidden(path, &["serde_json::Value"], &[]))
        .collect()
}

#[test]
fn issue_automation_stays_independent_and_stores_only_shared_issue_types() {
    let root = repo_root();
    for required in [
        "crates/domain/src/domain/issue_automation/mod.rs",
        "crates/domain/src/domain/issue_automation/policy.rs",
        "crates/domain/src/domain/issue_automation/triage.rs",
        "crates/domain/src/domain/issue_automation/decision.rs",
        "crates/services/src/application/service/issue_triage.rs",
        "crates/services/src/application/service/issue_decision.rs",
        "crates/services/src/application/service/issue_automation_policy.rs",
        "crates/ports/src/application/port/inbound/issue_automation_policy_query_port.rs",
        "crates/ports/src/application/port/outbound/issue_automation_policy_source_port.rs",
        "crates/outbound/src/adapter/outbound/filesystem/issue_automation_policy.rs",
        "crates/ports/src/application/port/outbound/issue_automation_store_port.rs",
        "crates/ports/src/application/port/outbound/issue_source_port.rs",
        "crates/ports/src/application/port/outbound/issue_creation_provenance_port.rs",
        "crates/ports/src/application/port/inbound/issue_form_install_port.rs",
        "crates/ports/src/application/port/outbound/issue_form_repository_port.rs",
        "crates/services/src/application/service/issue_form_install.rs",
        "crates/outbound/src/adapter/outbound/git/issue_form_repository.rs",
        "crates/services/src/application/service/issue_source_provenance.rs",
        "crates/ports/src/application/port/outbound/issue_collection_origin_port.rs",
        "crates/services/src/application/service/issue_collection.rs",
        "crates/outbound/src/adapter/outbound/git/issue_origin.rs",
        "crates/outbound/src/adapter/outbound/github/issue_source.rs",
        "crates/outbound/src/adapter/outbound/db/sqlite_issue_automation_store.rs",
        "crates/outbound/src/adapter/outbound/db/sqlite_issue_automation_store/decision.rs",
    ] {
        assert!(
            root.join(required).is_file(),
            "missing issue automation boundary: {required}"
        );
    }
    let mut violations = Vec::new();
    for boundary in ISSUE_AUTOMATION_BOUNDARY_PATHS {
        for path in rust_files_for_path(&root.join(boundary)) {
            if is_test_only_path(&path) {
                continue;
            }
            let source = fs::read_to_string(&path)
                .unwrap_or_else(|error| panic!("failed to read {}: {error}", path.display()));
            let mut references = issue_automation_dependency_violations(&source);
            if boundary.starts_with("crates/domain/src/domain/")
                || boundary.starts_with("crates/ports/src/application/port/")
            {
                references.extend(issue_automation_untyped_contract_payloads(&source));
            }
            for reference in references {
                violations.push(format!("{}: {reference}", relative_path(&root, &path)));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "issue automation boundary violations:\n{}",
        violations.join("\n")
    );
}

#[test]
fn issue_automation_guard_rejects_grouped_alias_and_relative_dependency_escapes() {
    for forbidden in [
        "use crate::domain::{planning as legacy, issue_work::IssueReference}; type Task = legacy::PlanningTask;",
        "use crate::domain::parallel_mode::ParallelTask;",
        "use crate::core as runtime; type State = runtime::State;",
        "use super::super::core::Runtime;",
        "use crate::adapter::outbound::db::SqlitePlanningAuthorityAdapter;",
        "use crate::application::port::outbound::issue_snapshot_port as snapshot; type Raw = snapshot::IssueRawFields;",
        "use crate::application::port::outbound::{evidence_vault_port as vault}; type Key = vault::VaultKey;",
    ] {
        assert!(
            !issue_automation_dependency_violations(forbidden).is_empty(),
            "forbidden automation dependency escaped: {forbidden}"
        );
    }
    for untyped in [
        "use serde_json as json; struct Untyped { payload: json::Value }",
        "struct Untyped { payload: serde_json::Value }",
    ] {
        assert!(
            !issue_automation_untyped_contract_payloads(untyped).is_empty(),
            "untyped payload escaped the automation contract: {untyped}"
        );
    }
    assert!(
        issue_automation_untyped_contract_payloads(
            "use crate::domain::issue_work::IssueSharedCopy; struct Typed { copy: IssueSharedCopy }"
        )
        .is_empty()
    );
    for allowed in [
        "use crate::domain::issue_work::{IssueReference, IssueSharedCopy, IssueFieldHash, IssueComparisonBasis};",
        "use core::fmt; struct State;",
        "// use crate::domain::planning::Task;\nfn safe() { let _ = \"IssueRawFields VaultKey\"; }",
        "#[cfg(test)] mod tests { use crate::domain::planning::Task; }",
    ] {
        assert!(
            issue_automation_dependency_violations(allowed).is_empty(),
            "safe automation dependency was rejected: {allowed}"
        );
    }
}

// 상태 모델은 시험에서도 Kernel이나 root 실행 계층을 다시 가져오지 않는다 (#2912).
fn issue_automation_journal_dependency_violations(source: &str) -> Vec<String> {
    rust_semantic_references_including_tests(source)
        .paths
        .into_iter()
        .filter(|path| {
            let segments = path.split("::").collect::<Vec<_>>();
            let journal = segments.iter().any(|segment| {
                matches!(
                    *segment,
                    "kernel_event" | "KernelEvent" | "RecordedKernelEvent"
                )
            });
            let root_integration = matches!(segments.first(), Some(&"crate" | &"self" | &"super"))
                && segments.iter().any(|segment| {
                    matches!(*segment, "application" | "adapter" | "composition" | "core")
                });
            journal || root_integration
        })
        .collect()
}

#[test]
fn issue_automation_domain_cannot_read_kernel_journal_even_in_tests() {
    let root = repo_root();
    for required in [
        "crates/domain/src/domain/issue_automation/timeline.rs",
        "crates/services/src/application/service/issue_timeline.rs",
        "crates/services/src/application/service/issue_timeline/tests.rs",
        "crates/domain/src/domain/kernel_event/issue_scope.rs",
    ] {
        assert!(
            root.join(required).is_file(),
            "missing timeline owner: {required}"
        );
    }
    let mut violations = Vec::new();
    for path in rust_files_for_path(&root.join("crates/domain/src/domain/issue_automation")) {
        let source = fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("failed to read {}: {error}", path.display()));
        for reference in issue_automation_journal_dependency_violations(&source) {
            violations.push(format!("{}: {reference}", relative_path(&root, &path)));
        }
    }
    assert!(
        violations.is_empty(),
        "Automation state and tests must not depend on Kernel/root integration:\n{}",
        violations.join("\n")
    );
}

#[test]
fn issue_automation_journal_guard_rejects_test_only_and_aliased_back_edges() {
    for forbidden in [
        "use crate::domain::kernel_event::KernelEvent;",
        "use crate::domain::{kernel_event as journal}; type Event = journal::RecordedKernelEvent;",
        "use crate::domain as domain; use domain::kernel_event as journal; type Event = journal::KernelEvent;",
        "use super::super::kernel_event::*;",
        "#[cfg(test)] mod tests { use crate::domain::kernel_event::KernelEvent; }",
        "#[cfg(test)] use crate::domain::kernel_event as journal;",
        "struct State; impl State { #[cfg(test)] fn replay(_: crate::domain::kernel_event::KernelEvent) {} }",
        "trait Replay { #[cfg(test)] fn replay(_: crate::domain::kernel_event::RecordedKernelEvent); }",
        "pub use crate::application::service::issue_timeline::project_issue_timeline;",
        "#[cfg(test)] mod tests { use crate::composition::issue_work_execution::AkraIssueWorkExecutionAdapter; }",
        "use super::super::super::adapter as host;",
        "use crate as root; type State = root::core::Runtime;",
    ] {
        assert!(
            !issue_automation_journal_dependency_violations(forbidden).is_empty(),
            "Automation journal back edge escaped: {forbidden}"
        );
    }
    for allowed in [
        "use crate::domain::issue_work::IssueReference;",
        "#[cfg(test)] mod tests { use super::*; use crate::domain::issue_automation::execution::IssueExecutionProgress; }",
        "use core::fmt; struct State;",
        "// use crate::domain::kernel_event::KernelEvent;\nfn safe() { let _ = \"RecordedKernelEvent\"; }",
    ] {
        assert!(
            issue_automation_journal_dependency_violations(allowed).is_empty(),
            "safe Automation value dependency rejected: {allowed}"
        );
    }
}

#[test]
fn cli_and_telegram_enter_application_through_inbound_ports() {
    assert_no_forbidden_references_in_paths(
        "CLI and Telegram production code must not depend on application service implementations",
        &[
            "src/adapter/inbound/cli.rs",
            "src/adapter/inbound/cli",
            "src/adapter/inbound/telegram_bot/message.rs",
            "src/adapter/inbound/telegram_bot/mod.rs",
        ],
        &["crate::application::service::"],
    );
}

#[test]
fn admin_api_enters_application_through_inbound_ports() {
    assert_no_forbidden_references_in_paths(
        "admin API production code must depend on inbound contracts, not service or outbound implementations",
        &["src/adapter/inbound/admin_api"],
        &[
            "crate::application::service::",
            "crate::application::port::outbound::",
        ],
    );
}

/*
 * plan 18 K4-9d D4: admin 의 planning 변경과 프로필 저장은 저장소 커널의 명령으로 간다. admin 조립이 admin adapter 에
 * 주는 port 의 메서드 가운데 저장 명령을 보내지 않는 것은 허용 목록에만 있다: 읽기, 초안의 편집 (설계 §3.4), 커널로
 * 가는 다른 길이 있는 초기화 (K4-9a).
 */
#[test]
fn admin_mutations_enter_the_repository_kernel_outside_an_allow_list() {
    let production = fs::read_to_string("src/composition/production.rs")
        .expect("production composition should load");
    let admin_assembly =
        top_level_function_source(&production, "build_admin_application_with_debug_harness");
    let admin_planning = top_level_function_source(&production, "admin_planning");
    assert!(
        admin_assembly.contains("Arc::new(admin_planning(")
            && admin_planning.contains("KernelRoutedPlanningAdmin::new(")
            && admin_assembly.contains("KernelRoutedParallelAgentProfiles::new("),
        "the admin assembly must hand the kernel-routed planning and profile ports to the admin adapter"
    );

    let routed = fs::read_to_string("src/composition/kernel_routed_planning_admin.rs")
        .expect("kernel-routed admin should load");
    let syntax = syn::parse_file(&routed).expect("kernel-routed admin should parse");
    let allowed_direct = [
        "workspace_dir",
        "load_overview",
        "load_runtime_summary",
        "load_management_view",
        "load_draft_session",
        "create_draft_session",
        "save_draft_session",
        "reset_workspace",
        "load_config",
    ];
    let mut checked = Vec::new();
    let mut violations = Vec::new();
    for item in &syntax.items {
        let syn::Item::Impl(item) = item else {
            continue;
        };
        let Some((_, trait_path, _)) = &item.trait_ else {
            continue;
        };
        let port = trait_path.to_token_stream().to_string();
        if !["PlanningAdminPort", "ParallelAgentProfilePort"].contains(&port.as_str()) {
            continue;
        }
        for item in &item.items {
            let syn::ImplItem::Fn(method) = item else {
                continue;
            };
            let name = method.sig.ident.to_string();
            let mut visitor = MethodCallLineVisitor::default();
            visitor.visit_block(&method.block);
            let sends = visitor.calls.iter().any(|(call, _)| call == "send");
            if !sends && !allowed_direct.contains(&name.as_str()) {
                violations.push(format!("{port}::{name}"));
            }
            checked.push(format!("{port}::{name}"));
        }
    }
    for routed_mutation in [
        "PlanningAdminPort::upsert_task",
        "PlanningAdminPort::delete_task",
        "PlanningAdminPort::upsert_direction",
        "PlanningAdminPort::delete_direction",
        "PlanningAdminPort::promote_draft_session",
        "PlanningAdminPort::export_active_files_for_edit",
        "PlanningAdminPort::apply_exported_files",
        "ParallelAgentProfilePort::save_config",
    ] {
        assert!(
            checked.iter().any(|method| method == routed_mutation),
            "the kernel-routed admin must implement {routed_mutation}"
        );
    }
    assert!(
        violations.is_empty(),
        "admin mutations must be sent to the repository kernel as stored commands, or be listed as allowed direct calls: {violations:?}"
    );
}

#[test]
fn admin_boundary_contracts_are_not_owned_by_service_modules() {
    let planning_port =
        fs::read_to_string("crates/ports/src/application/port/inbound/planning_admin_port.rs")
            .expect("planning admin inbound port should load");
    let debug_port =
        fs::read_to_string("crates/ports/src/application/port/inbound/admin_debug_port.rs")
            .expect("admin debug inbound port should load");
    let profile_domain = fs::read_to_string("crates/domain/src/domain/parallel_agent_profile.rs")
        .expect("parallel agent profile domain should load");
    let profile_service =
        fs::read_to_string("crates/services/src/application/service/parallel_agent_profile.rs")
            .expect("parallel agent profile service should load");
    let prompt_domain = fs::read_to_string("crates/domain/src/domain/app_server_prompt_log.rs")
        .expect("app-server prompt-log domain should load");
    let prompt_outbound = fs::read_to_string(
        "crates/ports/src/application/port/outbound/app_server_prompt_log_port.rs",
    )
    .expect("app-server prompt-log outbound port should load");

    assert!(planning_port.contains("pub trait PlanningAdminPort"));
    assert!(debug_port.contains("pub trait AdminDebugPort"));
    assert!(profile_domain.contains("pub struct ParallelAgentProfileConfig"));
    assert!(!profile_service.contains("pub struct ParallelAgentProfileConfig"));
    assert!(prompt_domain.contains("pub struct AppServerPromptInteractionRecord"));
    assert!(!prompt_outbound.contains("pub struct AppServerPromptInteractionRecord"));
}

#[test]
fn review_center_read_models_are_domain_owned() {
    let domain = fs::read_to_string("crates/domain/src/domain/review_center.rs")
        .expect("review center domain contracts should load");
    let outbound_port = fs::read_to_string(
        "crates/ports/src/application/port/outbound/review_center_repository_port.rs",
    )
    .expect("review center repository port should load");

    for contract in [
        "ReviewCenterThreadProjection",
        "ReviewCenterInboxItem",
        "ReviewCenterHistoryEntry",
    ] {
        assert!(
            domain.contains(&format!("pub struct {contract}")),
            "domain must own {contract}"
        );
        assert!(
            !outbound_port.contains(&format!("pub struct {contract}")),
            "outbound repository ports must consume, not own, {contract}"
        );
    }

    assert_no_forbidden_references(BoundaryRule {
        name: "inbound adapters must query review center through its inbound port",
        root: "src/adapter/inbound",
        fix: "call the inbound port in crates/ports/src/application/port/inbound/review_center_query_port.rs instead of the outbound repository port",
        forbidden_patterns: &["crate::application::port::outbound::review_center_repository_port"],
    });
}

#[test]
fn parallel_agent_profile_service_has_no_direct_filesystem_dependency() {
    assert_no_forbidden_references_in_paths(
        "parallel agent profile application service must use its repository port",
        &["crates/services/src/application/service/parallel_agent_profile.rs"],
        &[
            "std::fs",
            "std::path",
            "Path::",
            "PathBuf",
            "File::",
            "OpenOptions",
        ],
    );
}

#[test]
fn application_layer_has_no_core_runtime_dependencies() {
    // Static guard: core coordinates application services; application code must not call back into core.
    for root in APPLICATION_ROOTS {
        assert_no_forbidden_references(BoundaryRule {
            name: "application must not depend on the core app runtime boundary",
            root,
            fix: "move the shared type into src/application or crates/domain; core is a client of application, not the reverse",
            forbidden_patterns: &["crate::core::"],
        });
    }
}

#[test]
fn client_runtime_state_mutation_stays_behind_the_runtime_driver() {
    /*
     * Core is a client runtime outside the business hexagon. Adapters may dispatch
     * typed inputs and read snapshots, but direct controller/store mutation would
     * create a second ingress that bypasses effect ordering and correlation gates.
     */
    assert_no_forbidden_references(BoundaryRule {
        name: "inbound adapters must not construct or mutate client-runtime internals",
        root: "src/adapter/inbound",
        fix: "dispatch a typed input through the runtime driver and read its snapshot instead of touching CoreController or AppState",
        forbidden_patterns: &[
            "crate::core::app::CoreController",
            "crate::core::app::AppState",
            "crate::core::app::TurnStreamState",
            "crate::core::app::turn_stream::TurnStreamState",
        ],
    });

    let app_module = fs::read_to_string("src/core/app/mod.rs").unwrap();
    for forbidden in [
        "pub use controller::{CoreController",
        "pub use controller::CoreController",
        "pub use state::AppState",
        "pub use controller::state",
        "pub use turn_stream::TurnStreamState",
    ] {
        assert!(
            !app_module.contains(forbidden),
            "client-runtime mutation internals must not be publicly re-exported: {forbidden}"
        );
    }
    for required in [
        "pub(in crate::core) use controller::CoreController;",
        "pub(in crate::core) use turn_stream::TurnStreamState;",
    ] {
        assert!(
            app_module.contains(required),
            "client-runtime internal visibility contract is missing: {required}"
        );
    }

    let controller = fs::read_to_string("src/core/app/controller.rs").unwrap();
    assert!(
        controller.contains("pub(in crate::core) struct CoreController"),
        "CoreController must remain private to the client runtime"
    );
    assert!(
        controller.contains("pub(in crate::core) fn handle_input(&mut self, input: CoreInput)"),
        "only the client runtime driver may enter the root reducer"
    );

    let state = fs::read_to_string("src/core/app/controller/state.rs").unwrap();
    assert!(
        state.contains("pub(super) struct AppState"),
        "AppState must remain private to the root controller module"
    );
    assert!(
        controller.contains("mod state;") && controller.contains("use self::state::AppState;"),
        "the root reducer must own AppState in its private child module"
    );

    let turn_stream = fs::read_to_string("src/core/app/turn_stream.rs").unwrap();
    assert!(
        turn_stream.contains("pub(in crate::core) struct TurnStreamState"),
        "TurnStreamState must be impossible to name outside the client runtime"
    );
    assert!(
        !turn_stream.contains("TurnStreamTestHarness")
            && !app_module.contains("TurnStreamTestHarness"),
        "the removed TUI harness must not expose stream mutation across modules"
    );

    for (path, internal_type) in [
        (
            "src/core/app/approval.rs",
            "ApprovalReviewPersistenceCoordinator",
        ),
        (
            "src/core/app/planning_runtime.rs",
            "PlanningRuntimeCoordinator",
        ),
        (
            "src/core/app/planning_workspace.rs",
            "PlanningWorkspaceOperationCoordinator",
        ),
        (
            "src/core/app/conversation_turn_reducer.rs",
            "ConversationTurnFeatureReducer",
        ),
        ("src/core/app/session_reducer.rs", "SessionFeatureReducer"),
    ] {
        let source = fs::read_to_string(path).unwrap();
        assert!(
            source.contains(&format!("pub(super) struct {internal_type}"))
                && !source.contains(&format!("pub(crate) struct {internal_type}"))
                && !source.contains(&format!("pub struct {internal_type}")),
            "{internal_type} must remain private to the root reducer"
        );
    }
    for forbidden_reexport in [
        "use approval::ApprovalReviewPersistenceCoordinator",
        "use conversation_turn_reducer::ConversationTurnFeatureReducer",
        "use planning_runtime::PlanningRuntimeCoordinator",
        "use planning_workspace::PlanningWorkspaceOperationCoordinator",
        "use session_reducer::SessionFeatureReducer",
    ] {
        assert!(
            !app_module.contains(forbidden_reexport),
            "mutation coordinator must not be re-exported: {forbidden_reexport}"
        );
    }

    let driver = fs::read_to_string("src/core/runtime/driver.rs").unwrap();
    assert!(
        driver.contains("    fn from_parts(")
            && !driver.contains("pub(crate) fn from_parts(")
            && !driver.contains("pub fn from_parts("),
        "injecting a raw CoreController must not be part of the public runtime API"
    );
}

#[test]
fn app_state_authority_is_sealed_inside_the_root_controller() {
    let app_module =
        fs::read_to_string("src/core/app/mod.rs").expect("core app module source should load");
    let controller = fs::read_to_string("src/core/app/controller.rs")
        .expect("core controller source should load");
    let state = fs::read_to_string("src/core/app/controller/state.rs")
        .expect("core controller state source should load");

    verify_app_state_controller_seal(&app_module, &controller, &state)
        .unwrap_or_else(|error| panic!("AppState authority must remain root-owned: {error}"));
}

#[test]
fn app_state_authority_analyzer_rejects_visibility_and_writer_escapes() {
    let app_module =
        fs::read_to_string("src/core/app/mod.rs").expect("core app module source should load");
    let controller = fs::read_to_string("src/core/app/controller.rs")
        .expect("core controller source should load");
    let state = fs::read_to_string("src/core/app/controller/state.rs")
        .expect("core controller state source should load");

    let sibling_state = app_module.replacen(
        "pub mod turn_interrupt;",
        "mod state;\npub mod turn_interrupt;",
        1,
    );
    let error = verify_app_state_controller_seal(&sibling_state, &controller, &state)
        .expect_err("a sibling AppState module must be rejected");
    assert!(
        error.contains("must not declare a sibling `state` module"),
        "unexpected sibling-state analyzer error: {error}"
    );

    let visible_child = controller.replacen("mod state;", "pub(super) mod state;", 1);
    let error = verify_app_state_controller_seal(&app_module, &visible_child, &state)
        .expect_err("a visible controller state child must be rejected");
    assert!(
        error.contains("private child"),
        "unexpected state-module visibility analyzer error: {error}"
    );

    let visible_state = state.replacen(
        "pub(super) struct AppState",
        "pub(crate) struct AppState",
        1,
    );
    let error = verify_app_state_controller_seal(&app_module, &controller, &visible_state)
        .expect_err("a crate-visible AppState must be rejected");
    assert!(
        error.contains("restricted to its parent CoreController"),
        "unexpected AppState visibility analyzer error: {error}"
    );

    let visible_writer = state.replacen("pub(super) fn new()", "pub(crate) fn new()", 1);
    let error = verify_app_state_controller_seal(&app_module, &controller, &visible_writer)
        .expect_err("a crate-visible AppState method must be rejected");
    assert!(
        error.contains("must remain private or pub(super)"),
        "unexpected AppState method visibility analyzer error: {error}"
    );

    let visible_field = state.replacen(
        "    current: Arc<AppSnapshot>,",
        "    pub(super) current: Arc<AppSnapshot>,",
        1,
    );
    let error = verify_app_state_controller_seal(&app_module, &controller, &visible_field)
        .expect_err("a visible AppState storage field must be rejected");
    assert!(
        error.contains("storage field must remain private"),
        "unexpected AppState field visibility analyzer error: {error}"
    );

    let nested_writer = controller.replacen(
        "mod state;",
        "mod state;\n\
         mod escaped_writer {\n\
             use super::state::AppState;\n\
             fn mutate(state: &mut AppState) {\n\
                 state.mark_startup_loading();\n\
             }\n\
         }",
        1,
    );
    let error = verify_app_state_controller_seal(&app_module, &nested_writer, &state)
        .expect_err("a production controller child module must not inherit AppState authority");
    assert!(
        error.contains("must not declare production child modules"),
        "unexpected nested-writer analyzer error: {error}"
    );

    let macro_writer = controller.replacen(
        "mod state;",
        "mod state;\n\
         macro_rules! escaped_writer {\n\
             () => {\n\
                 mod escaped_writer {\n\
                     use super::state::AppState;\n\
                     fn mutate(state: &mut AppState) {\n\
                         state.mark_startup_loading();\n\
                     }\n\
                 }\n\
             };\n\
         }\n\
         escaped_writer!();",
        1,
    );
    let error = verify_app_state_controller_seal(&app_module, &macro_writer, &state)
        .expect_err("a production item macro must not manufacture an AppState writer module");
    assert!(
        error.contains("must not contain production item macros"),
        "unexpected macro-writer analyzer error: {error}"
    );

    let statement_macro_writer = format!(
        "{controller}\n\
         fn invoke_writer_macro() {{\n\
             escaped_writer!();\n\
         }}\n"
    );
    let error = verify_app_state_controller_seal(&app_module, &statement_macro_writer, &state)
        .expect_err("a statement macro must not manufacture a local AppState writer module");
    assert!(
        error.contains("must not contain production item macros"),
        "unexpected statement-macro analyzer error: {error}"
    );

    let expression_macro_writer = format!(
        "{controller}\n\
         fn invoke_writer_macro() {{\n\
             let _writer = escaped_writer!();\n\
         }}\n"
    );
    let error = verify_app_state_controller_seal(&app_module, &expression_macro_writer, &state)
        .expect_err("an expression macro must not manufacture a local AppState writer module");
    assert!(
        error.contains("must not contain production item macros"),
        "unexpected expression-macro analyzer error: {error}"
    );

    let allowed_macro_writer = format!(
        "{controller}\n\
         fn invoke_writer_macro() {{\n\
             assert!({{\n\
                 mod escaped_writer {{\n\
                     use super::state::AppState;\n\
                     fn mutate(state: &mut AppState) {{\n\
                         state.mark_startup_loading();\n\
                     }}\n\
                 }}\n\
                 true\n\
             }});\n\
         }}\n"
    );
    let error = verify_app_state_controller_seal(&app_module, &allowed_macro_writer, &state)
        .expect_err("an allowed macro must not hide a local AppState writer item");
    assert!(
        error.contains("must not contain production item macros"),
        "unexpected allowed-macro analyzer error: {error}"
    );

    let nested_macro_writer = format!(
        "{controller}\n\
         fn invoke_writer_macro() {{\n\
             assert!(external_writer!());\n\
         }}\n"
    );
    let error = verify_app_state_controller_seal(&app_module, &nested_macro_writer, &state)
        .expect_err("an allowed macro must not hide a nested writer macro");
    assert!(
        error.contains("must not contain production item macros"),
        "unexpected nested-macro analyzer error: {error}"
    );

    let attribute_writer = controller.replacen(
        "#[derive(Debug, Clone, PartialEq, Eq)]",
        "#[escaped_writer]\n#[derive(Debug, Clone, PartialEq, Eq)]",
        1,
    );
    let error = verify_app_state_controller_seal(&app_module, &attribute_writer, &state)
        .expect_err("a production attribute macro must not manufacture an AppState writer");
    assert!(
        error.contains("procedural attribute `escaped_writer`"),
        "unexpected attribute-macro analyzer error: {error}"
    );

    let derive_writer = controller.replacen(
        "#[derive(Debug, Clone, PartialEq, Eq)]",
        "#[derive(Debug, Clone, PartialEq, Eq, EscapedWriter)]",
        1,
    );
    let error = verify_app_state_controller_seal(&app_module, &derive_writer, &state)
        .expect_err("a production derive macro must not manufacture an AppState writer");
    assert!(
        error.contains("procedural attribute `derive`"),
        "unexpected derive-macro analyzer error: {error}"
    );

    let allowed_attribute = controller.replacen(
        "#[derive(Debug, Clone, PartialEq, Eq)]",
        "#[allow(dead_code)]\n#[derive(Debug, Clone, PartialEq, Eq)]",
        1,
    );
    verify_app_state_controller_seal(&app_module, &allowed_attribute, &state)
        .expect("safe built-in attributes and derives must remain allowed");

    let nested_state_writer = format!(
        "{state}\n\
         mod escaped_writer {{\n\
             use super::AppState;\n\
             fn mutate(state: &mut AppState) {{\n\
                 state.mark_startup_loading();\n\
             }}\n\
         }}\n"
    );
    let error = verify_app_state_controller_seal(&app_module, &controller, &nested_state_writer)
        .expect_err("the AppState child file must not delegate writer authority");
    assert!(
        error.contains("state child must not declare production child modules"),
        "unexpected nested state-writer analyzer error: {error}"
    );
}

#[test]
fn raw_core_runtime_api_is_crate_private_and_native_facade_is_bounded() {
    let core_module =
        fs::read_to_string("src/core/mod.rs").expect("core module source should load");
    let runtime_module =
        fs::read_to_string("src/core/runtime/mod.rs").expect("runtime module source should load");
    let driver = fs::read_to_string("src/core/runtime/driver.rs")
        .expect("runtime driver source should load");
    let mailbox = fs::read_to_string("src/core/runtime/input_mailbox.rs")
        .expect("runtime mailbox source should load");
    let native_facade = fs::read_to_string("src/kernel/native_client_runtime.rs")
        .expect("native client facade source should load");

    verify_client_runtime_api_boundary(
        &core_module,
        &runtime_module,
        &driver,
        &mailbox,
        &native_facade,
    )
    .unwrap_or_else(|error| panic!("client runtime API boundary must remain sealed: {error}"));

    let public_runtime_module =
        core_module.replacen("pub(crate) mod runtime;", "pub mod runtime;", 1);
    let error = verify_client_runtime_api_boundary(
        &public_runtime_module,
        &runtime_module,
        &driver,
        &mailbox,
        &native_facade,
    )
    .expect_err("making the raw runtime module public must fail");
    assert!(
        error.contains("core::runtime module"),
        "unexpected public runtime module error: {error}"
    );

    let public_runtime_type =
        driver.replacen("pub(crate) struct CoreRuntime", "pub struct CoreRuntime", 1);
    let error = verify_client_runtime_api_boundary(
        &core_module,
        &runtime_module,
        &public_runtime_type,
        &mailbox,
        &native_facade,
    )
    .expect_err("making CoreRuntime public must fail");
    assert!(
        error.contains("CoreRuntime visibility"),
        "unexpected public CoreRuntime error: {error}"
    );

    let public_mailbox = mailbox.replacen(
        "pub(crate) struct CoreInputSender",
        "pub struct CoreInputSender",
        1,
    );
    let error = verify_client_runtime_api_boundary(
        &core_module,
        &runtime_module,
        &driver,
        &public_mailbox,
        &native_facade,
    )
    .expect_err("making the completion sender public must fail");
    assert!(
        error.contains("CoreInputSender visibility"),
        "unexpected public mailbox error: {error}"
    );

    for extra_method in [
        "pub(crate) fn runtime_mut(&mut self) {}",
        // A read-only getter must not restore the obsolete client-facing workspace path.
        "pub(crate) fn parallel_view_workspace(&self) -> Option<&str> { None }",
    ] {
        let expanded_facade = native_facade.replacen(
            "impl NativeClientRuntime {",
            &format!("impl NativeClientRuntime {{\n    {extra_method}"),
            1,
        );
        let error = verify_client_runtime_api_boundary(
            &core_module,
            &runtime_module,
            &driver,
            &mailbox,
            &expanded_facade,
        )
        .expect_err("expanding the client facade must fail");
        assert!(
            error.contains("NativeClientRuntime API"),
            "unexpected expanded facade error: {error}"
        );
    }
}

#[test]
fn operator_keeps_cli_and_gateway_without_a_terminal_ui() {
    let root = repo_root();
    let inbound = root.join("src/adapter/inbound");
    let source = fs::read_to_string(inbound.join("mod.rs")).expect("inbound module must load");
    let syntax = syn::parse_file(&source).expect("inbound module must parse");
    let modules = syntax
        .items
        .iter()
        .filter_map(|item| match item {
            syn::Item::Mod(module) if !attributes_are_test_only(&module.attrs) => {
                Some(module.ident.to_string())
            }
            _ => None,
        })
        .collect::<HashSet<_>>();
    for name in ["cli", "gateway"] {
        assert!(modules.contains(name), "missing operator entry: {name}");
    }
    assert!(
        !modules.contains("tui"),
        "the terminal UI must not be wired back into production"
    );
    for path in ["tui", "tui.rs"] {
        assert!(
            !inbound.join(path).exists(),
            "the terminal UI source must stay removed: {path}"
        );
    }

    let manifest = fs::read_to_string(root.join("Cargo.toml")).expect("root manifest must load");
    let cargo: toml::Value = toml::from_str(&manifest).expect("root manifest must parse");
    let targets = cargo
        .get("target")
        .and_then(toml::Value::as_table)
        .into_iter()
        .flat_map(|targets| targets.values());
    for scope in std::iter::once(&cargo).chain(targets) {
        for section in ["dependencies", "build-dependencies", "dev-dependencies"] {
            let Some(dependencies) = scope.get(section).and_then(toml::Value::as_table) else {
                continue;
            };
            for (name, spec) in dependencies {
                let package = spec
                    .get("package")
                    .and_then(toml::Value::as_str)
                    .unwrap_or(name);
                assert!(
                    !matches!(package, "ratatui" | "crossterm"),
                    "operator must not depend on a TUI crate: {package}"
                );
            }
        }
    }
}

#[test]
fn native_kernel_uses_one_composition_owned_client_runtime_ingress() {
    assert_no_forbidden_references_in_paths(
        "CLI must not assemble or dispatch directly to the raw runtime",
        &["src/adapter/inbound/cli.rs", "src/adapter/inbound/cli"],
        &[
            "crate::core::runtime",
            "CoreRuntime",
            "crate::kernel::core_effect_runner",
            "CoreEffectRunner",
            "core_input_channel",
            ".dispatch_command(",
            ".dispatch_input(",
        ],
    );
    assert_no_semantic_references_in_paths(
        "CLI aliases must not expose raw runtime or terminal UI dependencies",
        &["src/adapter/inbound/cli.rs", "src/adapter/inbound/cli"],
        &[
            "crate::core::runtime",
            "crate::kernel::core_effect_runner",
            "ratatui",
            "crossterm",
        ],
        &["CoreRuntime", "CoreEffectRunner", "core_input_channel"],
    );

    let kernel_module =
        fs::read_to_string("src/kernel/mod.rs").expect("kernel module source should load");
    assert!(
        kernel_module.contains("pub(crate) mod native_client_runtime;"),
        "the kernel must expose the crate-private native client-runtime facade"
    );

    let facade_path = "src/kernel/native_client_runtime.rs";
    let facade_source =
        fs::read_to_string(facade_path).expect("native client-runtime facade source should load");
    let production_facade = production_lines(&facade_source)
        .into_iter()
        .map(|line| line.text)
        .collect::<Vec<_>>()
        .join("\n");
    let compact_facade = production_facade
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect::<String>();

    let client_contract_source = fs::read_to_string("src/core/native_client_port.rs")
        .expect("native client port should load");
    let compact_client_contract = production_lines(&client_contract_source)
        .into_iter()
        .map(|line| line.text)
        .collect::<Vec<_>>()
        .join("\n")
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect::<String>();

    let contract = syn::parse_file(&client_contract_source).expect("native client port must parse");
    for item in &contract.items {
        if let syn::Item::Trait(port) = item
            && port.ident == "NativeClientPort"
        {
            assert!(
                attributes_are_test_only(&port.attrs),
                "the retired TUI port must stay test-only"
            );
        }
    }
    assert!(
        !compact_client_contract.contains("ClearParallelDispatchWithheldReason"),
        "a TUI-only reset must not become a kernel command"
    );

    for required in [
        "pub(crate)structNativeClientRuntime",
        "core:NativeCoreRuntime",
        "parallel_control_plane:ParallelModeControlPlaneHandle<NativeParallelModeControlPlaneEventSink>",
        "parallel_completion_rx:Receiver<ParallelModeControlPlaneBackgroundEvent>",
        "pub(crate)fndispatch_client_event(&mutself,event:NativeClientEvent,)->NativeClientDispatchOutcome",
        "NativeClientEvent::Core(input)=>self.dispatch_core_input(*input)",
    ] {
        assert!(
            compact_facade.contains(required),
            "NativeClientRuntime must retain its typed facade contract: {required}"
        );
    }
    for required in [
        "pub(crate)enumNativeClientEvent",
        "pub(crate)fncore(input:CoreInput)->Self",
        "Self::Core(Box::new(input))",
    ] {
        assert!(
            compact_client_contract.contains(required),
            "Core must own the native client inbound contract: {required}"
        );
    }
    assert_eq!(
        compact_facade
            .matches("NativeClientEvent::Core(input)=>")
            .count(),
        1,
        "NativeClientRuntime must route Core input through exactly one unified client-event arm"
    );
    let dispatch_core_input = top_level_impl_method_source(&facade_source, "dispatch_core_input");
    let compact_dispatch_core_input = rust_code_without_comments_and_literals(&dispatch_core_input)
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect::<String>();
    assert_eq!(
        production_callable_reference_lines(&facade_source, "dispatch_input").len(),
        1,
        "the unified client event must enter the raw core runtime exactly once"
    );
    assert!(
        compact_dispatch_core_input.contains(
            "letoutcome=self.core.runtime.dispatch_input(input);self.reconcile_post_turn(outcome)"
        ),
        "the one raw Core ingress must immediately reconcile post-turn steps before returning to the caller (plan 19 Q2-2)"
    );
    assert!(
        !compact_facade.contains("NativeClientEvent::ParallelCompletion"),
        "parallel worker completion must remain private to NativeClientRuntime polling"
    );
    for forbidden_api in [
        "pub(crate)fndispatch_command(",
        "pub(crate)fndispatch_input(",
        "pub(crate)fnruntime_mut(",
        "pub(crate)fneffect_runner(",
        "pub(crate)fninput_sender(",
    ] {
        assert!(
            !compact_facade.contains(forbidden_api),
            "NativeClientRuntime must not expose a second mutable ingress: {forbidden_api}"
        );
    }

    let expected_owner = facade_path.to_string();
    for assembly_call in [
        "core_input_channel()",
        "CoreEffectRunner::new(",
        "CoreRuntime::new(",
        "bind_parallel_mode_source(",
    ] {
        let mut owners = Vec::new();
        for path in kernel_and_composition_files() {
            if is_test_only_path(&path) {
                continue;
            }
            let source = fs::read_to_string(&path)
                .unwrap_or_else(|error| panic!("failed to read {}: {error}", path.display()));
            let production_source = production_lines(&source)
                .into_iter()
                .map(|line| line.text)
                .collect::<Vec<_>>()
                .join("\n");
            if production_source.contains(assembly_call) {
                owners.push(relative_path(&repo_root(), &path));
            }
        }
        assert_eq!(
            owners.as_slice(),
            std::slice::from_ref(&expected_owner),
            "raw native client-runtime assembly must have one owner: {assembly_call}"
        );
    }
}

#[test]
fn native_client_event_routing_is_exhaustive() {
    let client_contract = fs::read_to_string("src/core/native_client_port.rs")
        .expect("native client port source should load");
    let facade = fs::read_to_string("src/kernel/native_client_runtime.rs")
        .expect("native client runtime source should load");

    verify_native_client_event_contract(&client_contract, &facade)
        .unwrap_or_else(|error| panic!("single ClientEvent contract must remain closed: {error}"));

    let unrouted_event = client_contract.replacen(
        "pub(crate) enum NativeClientEvent {",
        "pub(crate) enum NativeClientEvent {\n    UnroutedSemanticMutation,",
        1,
    );
    let error = verify_native_client_event_contract(&unrouted_event, &facade)
        .expect_err("a new event without an exact dispatch arm must fail");
    assert!(
        error.contains("exactly cover"),
        "unexpected unrouted event error: {error}"
    );

    let wildcard_router =
        facade.replacen("NativeClientEvent::ParallelTick { now } => {", "_ => {", 1);
    let error = verify_native_client_event_contract(&client_contract, &wildcard_router)
        .expect_err("a wildcard client-event route must fail");
    assert!(
        error.contains("wildcard"),
        "unexpected wildcard router error: {error}"
    );
}

#[test]
fn global_parallel_cleanup_notices_are_owned_by_application_projection() {
    let host_source = fs::read_to_string(
        repo_root()
            .join("crates/services/src/application/service/parallel_mode/control_plane/host.rs"),
    )
    .expect("parallel control-plane host source should load");
    let host_syntax =
        syn::parse_file(&host_source).expect("parallel control-plane host should parse");
    let presentation_fields = named_struct_fields(
        &host_syntax,
        "ParallelModeControlPlanePresentationProjection",
    );
    let global_runtime_notices = presentation_fields
        .iter()
        .find(|field| {
            field
                .ident
                .as_ref()
                .is_some_and(|ident| ident == "global_runtime_notices")
        })
        .expect("application presentation projection must own global runtime notices");
    assert!(
        is_single_generic_named_type(
            &global_runtime_notices.ty,
            "Vec",
            "ParallelModeGlobalRuntimeNoticeProjection",
        ),
        "application presentation projection must own Vec<ParallelModeGlobalRuntimeNoticeProjection>"
    );

    let control_plane_source = fs::read_to_string(
        repo_root()
            .join("crates/services/src/application/service/parallel_mode/control_plane/mod.rs"),
    )
    .expect("parallel control-plane runtime source should load");
    let control_plane_syntax = syn::parse_file(&control_plane_source)
        .expect("parallel control-plane runtime should parse");
    let notice_projection_fields = named_struct_fields(
        &control_plane_syntax,
        "ParallelModeGlobalRuntimeNoticeProjection",
    );
    assert!(
        !notice_projection_fields.is_empty()
            && notice_projection_fields
                .iter()
                .all(|field| !matches!(&field.ty, syn::Type::Reference(_))),
        "global runtime notice projection must contain owned fields without borrowed state"
    );
    assert!(
        notice_projection_fields
            .iter()
            .any(|field| is_named_path_type(&field.ty, "String")),
        "global runtime notice projection must own its rendered notice copy"
    );

    let presentation_projection =
        top_level_impl_method_source(&host_source, "presentation_projection");
    let compact_presentation_projection = presentation_projection
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect::<String>();
    assert!(
        compact_presentation_projection.contains("global_runtime_notices:service."),
        "one control-plane mutex snapshot must derive global notices from application authority"
    );

    let controller_source =
        fs::read_to_string(repo_root().join(
            "crates/services/src/application/service/parallel_mode/control_plane/controller.rs",
        ))
        .expect("parallel control-plane controller source should load");
    let controller_syntax = syn::parse_file(&controller_source)
        .expect("parallel control-plane controller should parse");
    let presentation_event = controller_syntax
        .items
        .iter()
        .find_map(|item| match item {
            syn::Item::Enum(item) if item.ident == "ParallelModeControlPlanePresentationEvent" => {
                Some(item)
            }
            _ => None,
        })
        .expect("parallel control-plane presentation event must exist");
    let marker = presentation_event
        .variants
        .iter()
        .find(|variant| variant.ident == "GlobalRuntimeNoticesChanged")
        .expect("control-plane presentation event must expose the invalidation marker");
    assert!(
        matches!(&marker.fields, syn::Fields::Unit),
        "GlobalRuntimeNoticesChanged must be a payload-free invalidation marker"
    );
    for retired_payload_variant in ["GlobalRuntimeNotice", "GlobalRuntimeNoticeCleared"] {
        assert!(
            presentation_event
                .variants
                .iter()
                .all(|variant| variant.ident != retired_payload_variant),
            "control-plane event must not publish retired payload writer {retired_payload_variant}"
        );
    }
    assert!(
        controller_source
            .matches("ParallelModeControlPlanePresentationEvent::GlobalRuntimeNoticesChanged")
            .count()
            >= 2,
        "cleanup failure and settlement must emit the payload-free presentation invalidation marker"
    );
}

#[test]
fn client_runtime_compile_dependencies_and_runtime_flow_are_documented_separately() {
    let english = fs::read_to_string("docs/reference/architecture.md").unwrap();
    for required in [
        "**compile-time source dependencies**",
        "**runtime flow**",
        "framework-free **Client Runtime**",
        "`RepositoryKernelRegistry`",
        "`CoreRuntime`, its effect executor, and its input mailbox are crate-private",
    ] {
        assert!(
            english.contains(required),
            "canonical architecture must document the client-runtime boundary: {required}"
        );
    }

    let korean = fs::read_to_string("docs/ko/reference/architecture.md").unwrap();
    for required in [
        "**컴파일 시점의 소스 의존성**",
        "**런타임 실행 흐름**",
        "framework 독립 **Client Runtime**",
        "`RepositoryKernelRegistry`",
        "`CoreRuntime`, effect executor, input mailbox는 library SDK가 아닌 crate-private",
    ] {
        assert!(
            korean.contains(required),
            "Korean architecture reference must document the client-runtime boundary: {required}"
        );
    }
}

#[test]
fn application_layer_has_no_ui_framework_dependencies() {
    // Static guard: UI framework imports in application compile cleanly but invert the hexagonal boundary.
    for root in APPLICATION_ROOTS {
        assert_no_forbidden_references(BoundaryRule {
            name: "application must not depend on TUI framework details",
            root,
            fix: "keep terminal and transport types in src/adapter/inbound; give the application plain request and response types",
            forbidden_patterns: &[
                "ratatui",
                "crossterm",
                "crate::adapter::inbound::tui",
                "crate::adapter::inbound::admin_api",
                "crate::adapter::inbound::telegram_bot",
            ],
        });
    }
}

#[test]
fn core_layer_only_depends_on_application_domain_and_core_modules() {
    // Static guard: core sits above application/domain and below inbound adapters. Any crate-local
    // dependency outside these prefixes is a new boundary that should be designed explicitly first.
    assert_only_allowed_crate_references(AllowedCrateReferenceRule {
        name: "core may only reference application, domain, and core modules",
        root: "src/core",
        allowed_prefixes: &["crate::application::", "crate::core::", "crate::domain::"],
    });
}

#[test]
fn future_core_layer_is_application_independent() {
    /*
     * Enforced boundary: the client runtime owns its contracts and composition
     * interprets effects, so application service types stay out of Core.
     */
    assert_no_forbidden_references(BoundaryRule {
        name: "future core layer must not depend directly on application modules",
        root: "src/core",
        fix: "define the contract in src/core or crates/domain and let src/composition map it to the application service",
        forbidden_patterns: &["crate::application::"],
    });
}

#[test]
fn future_core_app_contracts_are_application_dto_free() {
    /*
     * Enforced boundary: core/app exposes core-owned commands, effects, events,
     * and snapshots instead of application service DTOs.
     */
    assert_no_forbidden_references(BoundaryRule {
        name: "future core app contracts must not depend on application DTOs",
        root: "src/core/app",
        fix: "use a core-owned command, effect, event, or snapshot type and map the application DTO in src/composition",
        forbidden_patterns: &["crate::application::"],
    });
}

#[test]
fn future_core_app_public_contracts_are_core_owned() {
    /*
     * Enforced strict boundary: Core commands, effects, inputs, events, stream
     * snapshots, and app snapshots use core/domain-owned contracts.
     */
    assert_no_forbidden_references_in_paths(
        "future core/app public contracts must be core-owned and application DTO free",
        &[
            "src/core/app/approval.rs",
            "src/core/app/command.rs",
            "src/core/app/effect.rs",
            "src/core/app/event.rs",
            "src/core/app/manual_prompt.rs",
            "src/core/app/projection.rs",
            "src/core/app/queue.rs",
            "src/core/app/review_center.rs",
            "src/core/app/snapshot.rs",
            "src/core/app/controller/state.rs",
            "src/core/app/turn_steer.rs",
            "src/core/app/turn_stream.rs",
            "src/core/app/turn_submission.rs",
        ],
        CORE_APP_APPLICATION_CONTRACT_FORBIDDEN_PATTERNS,
    );
}

#[test]
fn core_layer_has_no_ui_transport_or_concrete_adapter_dependencies() {
    // Static guard: core is a headless application runtime. It may coordinate application services,
    // but it must not become a TUI, HTTP, Telegram, or concrete outbound adapter layer.
    assert_no_forbidden_references(BoundaryRule {
        name: "core must stay headless and depend on application contracts instead of adapters",
        root: "src/core",
        fix: "move the framework, transport, storage, or serialization code into an adapter and give core a plain contract",
        forbidden_patterns: &[
            "ratatui",
            "crossterm",
            "axum",
            "askama",
            "rusqlite",
            "tower",
            "which",
            "serde_json",
            "tracing_appender",
            "crate::adapter::inbound",
            "crate::adapter::outbound",
            "crate::composition::",
            "crate::diagnostics",
            "crate::subprocess",
            "crate::test_utils",
            "telegram_bot",
        ],
    });
}

#[test]
fn core_app_layer_has_no_effect_execution_dependencies() {
    // Static guard: core/app owns commands, events, snapshots, and reducer state only. Service
    // execution, threads, channels, ports, and IO belong in core/runtime or lower application ports.
    assert_no_forbidden_references(BoundaryRule {
        name: "core app must stay a pure contract and reducer layer",
        root: "src/core/app",
        fix: "return an effect from the reducer and execute it in src/core/runtime or src/composition",
        forbidden_patterns: &[
            "std::thread",
            "thread::spawn",
            "std::sync::mpsc",
            "mpsc::",
            "tokio::",
            "std::fs",
            "std::process",
            "Command::new",
            "crate::core::runtime::",
            "CoreRuntime",
            "CoreEffectRunner",
            "CoreEffectExecutor",
            "StartupService",
            "SessionService",
            "ConversationService",
            "PlanningServices",
            "PlanningRuntimeUseCases",
            "ParallelModeTurnService",
            "ManualPromptPreparationService",
            "PostTurnEvaluationService",
            "crate::application::port::",
        ],
    });
}

#[test]
fn future_core_runtime_does_not_hold_raw_application_services() {
    /*
     * Enforced boundary: core/runtime keeps only the effect contract and never
     * stores concrete application services.
     */
    assert_no_forbidden_references(BoundaryRule {
        name: "future core runtime must depend on a narrow application facade instead of raw services",
        root: "src/core/runtime",
        fix: "hold the effect facade trait instead of the service; src/composition implements the facade with the services",
        forbidden_patterns: &[
            "startup_service: StartupService",
            "session_service: SessionService",
            "conversation_service: ConversationService",
            "planning_runtime: PlanningRuntimeUseCases",
            "parallel_mode_turn_service: ParallelModeTurnService",
            "manual_prompt_preparation_service: ManualPromptPreparationService",
            "post_turn_evaluation_service: PostTurnEvaluationService",
        ],
    });
}

#[test]
fn future_core_runtime_uses_application_facade_not_service_modules() {
    /*
     * Enforced boundary: composition implements the effect facade; core/runtime
     * does not import service modules or call application services directly.
     */
    assert_no_forbidden_references(BoundaryRule {
        name: "future core runtime must call an application facade instead of raw service modules",
        root: "src/core/runtime",
        fix: "call the effect facade trait; src/composition implements it with the application services",
        forbidden_patterns: CORE_RUNTIME_RAW_APPLICATION_SERVICE_FORBIDDEN_PATTERNS,
    });
}

#[test]
fn core_runtime_driver_stays_service_agnostic() {
    // Static guard: the runtime loop may dispatch effects through a trait, but concrete application
    // service wiring belongs to CoreEffectRunner so the command loop stays reusable and testable.
    assert_no_forbidden_references_in_paths(
        "core runtime driver must not own application service or domain dependencies",
        &["src/core/runtime/driver.rs"],
        &[
            "crate::application::",
            "crate::domain::",
            "crate::adapter::",
            "crate::composition::",
            "CoreEffectRunner",
            "StartupService",
            "SessionService",
            "ConversationService",
            "PlanningServices",
            "PlanningRuntimeUseCases",
            "ParallelModeTurnService",
            "ManualPromptPreparationService",
            "PostTurnEvaluationService",
            "std::thread",
            "thread::spawn",
        ],
    );
}

#[test]
fn core_runtime_has_no_concrete_boundary_or_framework_dependencies() {
    // Static guard: core/runtime may execute application services, but it must not instantiate
    // concrete adapters, ports, process commands, persistence, telemetry, or UI/web frameworks.
    assert_no_forbidden_references(BoundaryRule {
        name: "core runtime must execute effects without owning concrete infrastructure boundaries",
        root: "src/core/runtime",
        fix: "send the effect through the effect facade; the concrete IO, process, and adapter code belongs to src/composition or src/adapter",
        forbidden_patterns: &[
            "crate::adapter::",
            "crate::composition::",
            "crate::application::port::",
            "crate::diagnostics",
            "crate::subprocess",
            "std::fs",
            "std::process",
            "Command::new",
            "tokio::",
            "ratatui",
            "crossterm",
            "axum",
            "askama",
            "rusqlite",
            "Sqlite",
            "Filesystem",
            "CodexAppServer",
            "Github",
            "Telegram",
            "tower",
            "which",
            "serde_json",
            "tracing::",
        ],
    });
}

#[test]
fn core_runtime_worker_modules_stay_private_to_effect_boundary() {
    // Static guard: workers such as turn submission are implementation detail behind the
    // composition-owned CoreEffectRunner, not public core/runtime API.
    let repo_root = repo_root();
    let runtime_mod_path = repo_root.join("src/core/runtime/mod.rs");
    let source = fs::read_to_string(&runtime_mod_path).unwrap_or_else(|error| {
        panic!("failed to read {}: {error}", runtime_mod_path.display());
    });
    let kernel_mod_path = repo_root.join("src/kernel/mod.rs");
    let kernel_source = fs::read_to_string(&kernel_mod_path).unwrap_or_else(|error| {
        panic!("failed to read {}: {error}", kernel_mod_path.display());
    });

    assert!(
        !source.contains("turn_submission"),
        "turn submission worker module must not live under core/runtime"
    );
    assert!(
        kernel_source.contains("pub(crate) mod core_turn_submission;"),
        "turn submission worker module must stay crate-private behind the kernel CoreEffectRunner"
    );
    assert!(
        !kernel_source.contains("pub mod core_turn_submission;"),
        "turn submission worker module must not become part of a public composition contract"
    );
}

#[test]
fn core_effect_workers_share_one_redacted_panic_totality_boundary() {
    let runner = fs::read_to_string("src/kernel/core_effect_runner.rs")
        .expect("core effect runner source should load");
    let turn_submission = fs::read_to_string("src/kernel/core_turn_submission.rs")
        .expect("turn submission worker source should load");
    let worker = fs::read_to_string("src/kernel/core_effect_worker.rs")
        .expect("shared core effect worker source should load");

    let mut raw_spawn_owners = Vec::new();
    for path in kernel_and_composition_files() {
        if is_test_only_path(&path) {
            continue;
        }
        let source = fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("failed to read {}: {error}", path.display()));
        for line in production_callable_reference_lines(&source, "spawn") {
            raw_spawn_owners.push(format!("{}:{line}", path.display()).replace('\\', "/"));
        }
    }
    // plan 18 K3-2: the long-lived kernel host thread is the one other spawn. It runs the kernel
    // loop, not effect work, so it stays outside the effect worker boundary.
    raw_spawn_owners.retain(|owner| !owner.contains("src/kernel/kernel_host.rs:"));
    assert!(
        raw_spawn_owners.len() == 1
            && raw_spawn_owners[0].contains("src/kernel/core_effect_worker.rs:"),
        "the shared worker boundary must own the only production thread spawn in the kernel and composition: {raw_spawn_owners:?}"
    );
    assert!(
        worker.contains("catch_redacted_worker_unwind(work)")
            && worker.contains("spawn_effect_completion_worker")
            && worker.contains("spawn_worker_with_panic_fallback")
            && worker.contains("spawn_joinable_redacted_worker"),
        "one-shot, outer turn, and joined stream workers must all use the shared redacted boundary"
    );

    let production_runner = production_source_before_inline_tests(&runner);
    assert!(
        !production_runner.contains("pub fn spawn_"),
        "Core effect worker entrypoints must stay private behind exhaustive CoreEffect dispatch"
    );
    assert!(
        production_runner.contains("failed_review_center_snapshot(")
            && production_runner.contains("queue_mutation_panic_completion(")
            && production_runner.contains("post_turn_evaluation_failure_execution("),
        "non-Result completion shapes must keep explicit typed panic settlements"
    );
    assert!(
        turn_submission.contains("settle_turn_submission_panic(")
            && turn_submission.contains("finalize_after_stream_completion(true)")
            && !turn_submission.contains("panic_payload_summary"),
        "turn panic recovery must settle the slot lifecycle without exposing panic payloads"
    );

    let post_turn =
        fs::read_to_string("crates/services/src/application/service/post_turn_evaluation.rs")
            .expect("post-turn evaluation source should load");
    let production_post_turn = production_source_before_inline_tests(&post_turn);
    assert!(
        production_post_turn.contains("catch_redacted_worker_unwind(|| service.evaluate(request))")
            && !production_post_turn.contains("std::panic::catch_unwind"),
        "the nested post-turn evaluator must preserve the redacted panic boundary"
    );
}

#[test]
fn core_effect_dispatch_is_ast_exhaustive_and_completion_total() {
    let effect_source =
        fs::read_to_string("src/core/app/effect.rs").expect("CoreEffect source should load");
    let runner_source = fs::read_to_string("src/kernel/core_effect_runner.rs")
        .expect("CoreEffectRunner source should load");
    let turn_submission_source = fs::read_to_string("src/kernel/core_turn_submission.rs")
        .expect("turn submission worker source should load");

    verify_core_effect_totality_contract(&effect_source, &runner_source, &turn_submission_source)
        .unwrap_or_else(|error| panic!("CoreEffect totality contract violated: {error}"));
}

#[test]
fn core_effect_totality_analyzer_rejects_dispatch_and_sink_bypasses() {
    let effect_source =
        fs::read_to_string("src/core/app/effect.rs").expect("CoreEffect source should load");
    let runner_source = fs::read_to_string("src/kernel/core_effect_runner.rs")
        .expect("CoreEffectRunner source should load");
    let turn_submission_source = fs::read_to_string("src/kernel/core_turn_submission.rs")
        .expect("turn submission worker source should load");
    let reject_runner = |source: String, expected| {
        assert_core_effect_totality_rejects(
            &effect_source,
            &source,
            &turn_submission_source,
            expected,
        );
    };

    assert_core_effect_totality_rejects(
        &effect_source.replacen(
            "pub enum CoreEffect {",
            "pub enum CoreEffect {\n    Unsettled,",
            1,
        ),
        &runner_source,
        &turn_submission_source,
        "enum variants must exactly match",
    );
    reject_runner(
        runner_source.replacen("CoreEffect::RunStartupChecks { correlation } =>", "_ =>", 1),
        "one exact CoreEffect variant",
    );
    reject_runner(
        runner_source.replacen(
            "CoreEffect::RunStartupChecks { correlation } =>",
            "CoreEffect::RunStartupChecks { correlation } if true =>",
            1,
        ),
        "must not use a match guard",
    );
    reject_runner(
        runner_source.replacen(
            "self.spawn_startup_checks(correlation);",
            "if true { self.spawn_startup_checks(correlation); }",
            1,
        ),
        "one unconditional top-level launcher",
    );
    reject_runner(
        runner_source.replacen(
            "self.spawn_startup_checks(correlation);",
            "self.startup_service.run_checks(\".\");\n                self.spawn_startup_checks(correlation);",
            1,
        ),
        "exact audited dispatch shape",
    );
    reject_runner(
        runner_source.replacen(
            "spawn_effect_completion_worker(input_sender, panic_completion, move || {",
            "run_unsettled_worker(input_sender, panic_completion, move || {",
            1,
        ),
        "one audited top-level sink",
    );
    reject_runner(
        runner_source.replacen(
            "CoreEffectRunner::run_effect(self, effect)",
            "self.run_effect(effect)",
            1,
        ),
        "must delegate exactly",
    );
}

#[test]
fn manual_prompt_and_stop_provider_io_never_run_inline_in_core_effect_dispatch() {
    let runner = fs::read_to_string("src/kernel/core_effect_runner.rs")
        .expect("core effect runner source should load");
    let run_effect = runner
        .split_once("pub fn run_effect(&self, effect: CoreEffect) -> Option<CoreInput> {")
        .and_then(|(_, body)| body.split_once("fn spawn_session_catalog_load("))
        .map(|(body, _)| body)
        .expect("core effect dispatch should have a bounded source body");

    assert!(
        run_effect.contains("self.spawn_manual_prompt_preparation(*request, permit);")
            && run_effect
                .contains("self.spawn_stop_request_attempt(correlation, attempt, permit);")
            && run_effect.contains(
                "self.spawn_turn_interrupt_attempt(correlation, thread_id, turn_id, permit);"
            ),
        "manual prompt preparation and stop requests must dispatch their background workers"
    );
    assert!(
        run_effect.contains("CoreEffect::CancelManualPromptPreparation { correlation }")
            && run_effect.contains("CoreEffect::InvalidateStopRequest { correlation }")
            && run_effect.contains(".invalidate(correlation.generation);"),
        "manual cancellation and stop lifecycle invalidation must reach the worker permits"
    );
    assert!(
        !run_effect.contains(".prepare(")
            && !run_effect.contains(".request_stop_all_sessions(")
            && !run_effect.contains(".request_turn_interrupt("),
        "core effect dispatch must not execute manual preparation or stop provider I/O inline"
    );

    let manual_worker = runner
        .split_once("fn spawn_manual_prompt_preparation(")
        .and_then(|(_, body)| body.split_once("fn spawn_stop_request_attempt("))
        .map(|(body, _)| body)
        .expect("manual preparation worker should have a bounded source body");
    let stop_worker = runner
        .split_once("fn spawn_stop_request_attempt(")
        .and_then(|(_, body)| body.split_once("fn spawn_approval_decision_submission("))
        .map(|(body, _)| body)
        .expect("stop request worker should have a bounded source body");
    assert!(
        manual_worker.contains("spawn_effect_completion_worker_with_recovery(")
            && manual_worker.contains("catch_redacted_worker_unwind(")
            && manual_worker.contains("service.prepare_guarded(request, &|| permit.is_active())"),
        "manual preparation must run behind its cancellation and panic boundary"
    );
    assert!(
        stop_worker.contains("spawn_effect_completion_worker_with_recovery(")
            && stop_worker.contains("catch_redacted_worker_unwind(")
            && stop_worker.contains("if !permit.is_active()")
            && stop_worker.contains("conversation_service.request_stop_all_sessions()"),
        "stop provider execution must run behind its lifecycle and panic boundary"
    );
    let interrupt_worker = runner
        .split_once("fn spawn_turn_interrupt_attempt(")
        .and_then(|(_, body)| body.split_once("fn spawn_approval_decision_submission("))
        .map(|(body, _)| body)
        .expect("turn interrupt worker should have a bounded source body");
    assert!(
        interrupt_worker.contains("spawn_effect_completion_worker_with_recovery(")
            && interrupt_worker.contains("catch_redacted_worker_unwind(")
            && interrupt_worker.contains("if !permit.is_active()")
            && interrupt_worker
                .contains("conversation_service.request_turn_interrupt(&thread_id, &turn_id)"),
        "targeted turn interrupts must run behind the same lifecycle and panic boundary"
    );
}

#[test]
fn parallel_control_plane_effect_dispatch_is_ast_exhaustive_and_panic_total() {
    let effect_source = fs::read_to_string(
        "crates/services/src/application/service/parallel_mode/control_plane/mod.rs",
    )
    .expect("parallel control-plane effect source should load");
    let controller_source = fs::read_to_string(
        "crates/services/src/application/service/parallel_mode/control_plane/controller.rs",
    )
    .expect("parallel control-plane controller source should load")
    .replace("\r\n", "\n");
    let runner_source = fs::read_to_string(
        "crates/services/src/application/service/parallel_mode/control_plane/effect_runner.rs",
    )
    .expect("parallel control-plane effect runner source should load");

    verify_parallel_control_plane_effect_totality_contract(
        &effect_source,
        &controller_source,
        &runner_source,
    )
    .unwrap_or_else(|error| {
        panic!("parallel control-plane effect totality contract violated: {error}")
    });
}

#[test]
fn parallel_control_plane_effect_totality_analyzer_rejects_bypasses_without_fixture_noise() {
    let effect_source = fs::read_to_string(
        "crates/services/src/application/service/parallel_mode/control_plane/mod.rs",
    )
    .expect("parallel control-plane effect source should load");
    let controller_source = fs::read_to_string(
        "crates/services/src/application/service/parallel_mode/control_plane/controller.rs",
    )
    .expect("parallel control-plane controller source should load")
    .replace("\r\n", "\n");
    let runner_source = fs::read_to_string(
        "crates/services/src/application/service/parallel_mode/control_plane/effect_runner.rs",
    )
    .expect("parallel control-plane effect runner source should load")
    .replace("\r\n", "\n");
    let reject = |effect: &str, controller: &str, runner: &str, expected: &str| {
        let error =
            verify_parallel_control_plane_effect_totality_contract(effect, controller, runner)
                .expect_err("mutated parallel effect contract must be rejected");
        assert!(
            error.contains(expected),
            "unexpected parallel effect analyzer failure; expected `{expected}`, got `{error}`"
        );
    };

    reject(
        &effect_source.replacen(
            "pub enum ParallelModeControlPlaneEffect {",
            "pub enum ParallelModeControlPlaneEffect {\n    Unsettled,",
            1,
        ),
        &controller_source,
        &runner_source,
        "enum variants must exactly match",
    );
    reject(
        &effect_source,
        &controller_source.replacen(
            "ParallelModeControlPlaneEffect::EnterParallelMode {",
            "_ /* hidden bypass */ | ParallelModeControlPlaneEffect::EnterParallelMode {",
            1,
        ),
        &runner_source,
        "or-patterns are forbidden",
    );
    reject(
        &effect_source,
        &controller_source.replacen(
            "initial_pool_reset_required,\n            } => {",
            "initial_pool_reset_required,\n            } if true => {",
            1,
        ),
        &runner_source,
        "must not use a match guard",
    );
    reject(
        &effect_source,
        &controller_source.replacen(
            "                    return self.drain_outcome(outcome);",
            "                    return Vec::new();",
            1,
        ),
        &runner_source,
        "explicit synchronous settlement",
    );
    reject(
        &effect_source,
        &controller_source,
        &runner_source.replacen(
            "spawn_parallel_effect_completion_worker(event_sink, panic_completion, move || {",
            "spawn_unchecked_worker(event_sink, panic_completion, move || {",
            1,
        ),
        "shared panic-total completion sink",
    );

    let fixture_controller = format!(
        "{controller_source}\n#[cfg(test)] mod bypass_fixture {{ fn run_effect() {{ match () {{ _ if true => std::thread::spawn(|| {{}}), _ => unreachable!() }}; }} }}",
    );
    let fixture_runner = format!(
        "{runner_source}\n#[cfg(test)] fn spawn_unchecked_fixture() {{ std::thread::spawn(|| panic!(\"fixture\")); }}",
    );
    verify_parallel_control_plane_effect_totality_contract(
        &effect_source,
        &fixture_controller,
        &fixture_runner,
    )
    .expect("test-only bypass fixtures must not create production false positives");
}

#[test]
fn core_layer_does_not_bypass_parallel_control_plane_gate() {
    // Parallel mode already has an application single-writer gate. Core may eventually
    // expose a projection of that state, but it must not own the raw service, host
    // internals, runtime store, or gate-owned wake/effect machinery.
    assert_no_forbidden_references(BoundaryRule {
        name: "core must not bypass the parallel control-plane single-writer gate",
        root: "src/core",
        fix: "read a projection of the parallel state and send commands through the application gate; never hold the parallel services or stores",
        forbidden_patterns: &[
            "ParallelModeService",
            "ParallelModeControlPlaneService",
            "ParallelModeControlPlaneRuntime",
            "ParallelModeControlPlaneRuntimeStore",
            "ParallelModeControlPlaneWake",
            "ParallelModeControlPlaneEffectId",
        ],
    });
}

#[test]
fn parallel_supervisor_inspection_never_runs_inline_under_the_control_plane_mutex() {
    assert_no_forbidden_references_in_paths(
        "parallel supervisor inspection must dispatch a worker before touching filesystem, Git, or SQLite state",
        &["crates/services/src/application/service/parallel_mode/control_plane/controller.rs"],
        &[
            ".inspect_supervisor(",
            ".load_runtime_projection_or_invalid(",
            ".inspect_readiness(",
            ".build_supervisor_snapshot(",
            ".reconcile_supervisor_snapshot(",
        ],
    );

    let runner = fs::read_to_string(
        "crates/services/src/application/service/parallel_mode/control_plane/effect_runner.rs",
    )
    .expect("parallel control-plane effect runner source should load")
    .replace("\r\n", "\n");
    let inspection_worker = runner
        .split_once("pub fn spawn_supervisor_inspection(")
        .and_then(|(_, body)| body.split_once("pub fn spawn_orchestrator_tick("))
        .map(|(body, _)| body)
        .expect("parallel supervisor inspection worker should have a bounded source body");
    assert!(
        runner.contains("pub fn spawn_supervisor_inspection(")
            && inspection_worker.contains(".reconcile_supervisor_snapshot_guarded(")
            && inspection_worker.contains(
                "ParallelModeControlPlaneBackgroundEvent::SupervisorInspectionCompleted",
            ),
        "parallel supervisor inspection must reconcile through an epoch guard and complete through the background worker event path"
    );
    assert!(
        !inspection_worker.contains(".reconcile_supervisor_snapshot("),
        "the async inspection worker must not call the unguarded reconciliation path"
    );
    let parallel_service =
        fs::read_to_string("crates/services/src/application/service/parallel_mode/mod.rs")
            .expect("parallel mode service source should load");
    assert!(
        parallel_service.contains("fn reconcile_supervisor_snapshot_guarded(")
            && parallel_service.contains("permit.with_active_commit(reconcile)"),
        "the guarded inspection reconcile must linearize its final pool mutation with epoch cancellation"
    );
}

#[test]
fn parallel_pending_dispatch_poll_never_reads_authority_under_the_control_plane_mutex() {
    assert_no_forbidden_references_in_paths(
        "parallel pending-dispatch polling must dispatch a worker before reading SQLite or filesystem authority",
        &["crates/services/src/application/service/parallel_mode/control_plane/controller.rs"],
        &[
            ".pending_dispatch_wake(",
            ".load_runtime_projections(",
            ".load_runtime_projection_or_invalid(",
        ],
    );

    let controller = fs::read_to_string(
        "crates/services/src/application/service/parallel_mode/control_plane/controller.rs",
    )
    .expect("parallel control-plane controller source should load");
    assert!(
        controller.contains(".spawn_pending_dispatch_wake_poll(correlation);"),
        "the controller must dispatch pending-wake authority reads through the async effect runner"
    );
    let runner = fs::read_to_string(
        "crates/services/src/application/service/parallel_mode/control_plane/effect_runner.rs",
    )
    .expect("parallel control-plane effect runner source should load")
    .replace("\r\n", "\n");
    let poll_worker = runner
        .split_once("pub fn spawn_pending_dispatch_wake_poll(")
        .and_then(|(_, body)| body.split_once("pub fn spawn_dispatch_command_mutation("))
        .map(|(body, _)| body)
        .expect("pending dispatch poll worker should have a bounded source body");
    assert!(
        poll_worker.contains("spawn_parallel_effect_completion_worker(")
            && poll_worker.contains(".pending_dispatch_wake(")
            && poll_worker
                .contains("ParallelModeControlPlaneBackgroundEvent::PendingDispatchWakePolled"),
        "pending dispatch polling must perform authority I/O inside the panic-total completion worker"
    );
    let runtime = fs::read_to_string(
        "crates/services/src/application/service/parallel_mode/control_plane/mod.rs",
    )
    .expect("parallel control-plane runtime source should load");
    assert!(
        runtime.contains("ParallelModePendingDispatchPollCorrelation")
            && runtime.contains("pending_dispatch_poll_in_flight"),
        "pending dispatch polling must retain typed operation/workspace/epoch correlation before worker dispatch"
    );
}

#[test]
fn parallel_dispatch_mutations_never_run_inline_under_the_control_plane_mutex() {
    assert_no_forbidden_references_in_paths(
        "parallel dispatch enqueue and cancellation must dispatch a worker before touching durable authority",
        &[
            "crates/services/src/application/service/parallel_mode/control_plane/controller.rs",
            "crates/services/src/application/service/parallel_mode/control_plane/host.rs",
        ],
        &[
            ".load_runtime_projection_or_invalid(",
            ".enqueue_dispatch_commands_for_event(",
            ".enqueue_dispatch_commands_for_trigger(",
            ".cancel_dispatch_commands(",
        ],
    );

    let runner = fs::read_to_string(
        "crates/services/src/application/service/parallel_mode/control_plane/effect_runner.rs",
    )
    .expect("parallel control-plane effect runner source should load")
    .replace("\r\n", "\n");
    let mutation_worker = runner
        .split_once("pub fn spawn_dispatch_command_mutation(")
        .and_then(|(_, body)| {
            body.split_once("\n    }\n}\n\nfn supervisor_refresh_started_payload")
        })
        .map(|(body, _)| body)
        .expect("parallel dispatch mutation worker should have a bounded source body");
    let (before_spawn, worker_closure) = mutation_worker
        .split_once("spawn_parallel_effect_completion_worker(")
        .expect("parallel dispatch mutation must use the audited completion worker");
    for forbidden in [
        ".load_runtime_projection_or_invalid(",
        ".enqueue_dispatch_commands_for_event(",
        ".enqueue_dispatch_commands_for_trigger(",
        ".cancel_dispatch_commands(",
    ] {
        assert!(
            !before_spawn.contains(forbidden),
            "parallel dispatch mutation must not perform {forbidden} before spawning its worker"
        );
    }
    for required in [
        ".load_runtime_projection_or_invalid(",
        ".enqueue_dispatch_commands_for_event(",
        ".enqueue_dispatch_commands_for_trigger(",
        ".cancel_dispatch_commands(",
        "ParallelModeControlPlaneBackgroundEvent::DispatchMutationCompleted",
    ] {
        assert!(
            worker_closure.contains(required),
            "parallel dispatch mutation closure must exclusively own {required}"
        );
    }

    let runtime = fs::read_to_string(
        "crates/services/src/application/service/parallel_mode/control_plane/mod.rs",
    )
    .expect("parallel control-plane runtime source should load");
    for required in [
        "ParallelModeDispatchMutationCorrelation",
        "ParallelModeDispatchCleanupCorrelation",
        "dispatch_mutation_in_flight",
        "next_dispatch_mutation_operation_id",
        "pending_dispatch_mutations: VecDeque",
        "canonical_enqueue_trigger",
        "RetryUnsettledDispatchCleanup",
        "unsettled_dispatch_cleanups: VecDeque",
        "MAX_UNSETTLED_DISPATCH_CLEANUPS",
    ] {
        assert!(
            runtime.contains(required),
            "dispatch mutation ordering must retain {required}"
        );
    }

    let controller = fs::read_to_string(
        "crates/services/src/application/service/parallel_mode/control_plane/controller.rs",
    )
    .expect("parallel control-plane controller source should load");
    let pulse = controller
        .split_once("    pub fn tick(")
        .and_then(|(_, body)| body.split_once("    fn cleanup_retry_interval_due("))
        .map(|(body, _)| body)
        .expect("parallel control-plane pulse should have a bounded source body");
    let refresh_position = pulse
        .find("ParallelModeControlPlaneCommand::RefreshSupervisor")
        .expect("pulse should retain supervisor refresh");
    let poll_position = pulse
        .find("poll_pending_dispatch_wake")
        .expect("pulse should retain pending wake poll");
    let cleanup_fallback_position = pulse
        .rfind("start_cleanup_retry")
        .expect("pulse should retain a bounded cleanup fallback");
    assert!(
        pulse.contains("oldest_unsettled_dispatch_cleanup")
            && pulse.contains("cleanup_retry_deferred")
            && refresh_position < poll_position
            && poll_position < cleanup_fallback_position,
        "the production pulse must preserve refresh then poll priority before its fair cleanup fallback"
    );
    let cleanup_driver = controller
        .split_once("    fn start_cleanup_retry(")
        .and_then(|(_, body)| body.split_once("    pub fn supervisor_refresh_due("))
        .map(|(body, _)| body)
        .expect("cleanup retry driver should have a bounded source body");
    assert!(
        cleanup_driver.contains("RetryUnsettledDispatchCleanup")
            && cleanup_driver.contains("last_cleanup_retry_at")
            && !cleanup_driver.contains("last_orchestrator_wake_poll_at"),
        "typed cleanup retry cadence must not consume the pending-wake poll cadence"
    );
}

#[test]
fn parallel_post_turn_continuation_reuses_the_accepted_runtime_projection() {
    let runner = fs::read_to_string(
        "crates/services/src/application/service/parallel_mode/control_plane/effect_runner.rs",
    )
    .expect("parallel control-plane effect runner source should load");
    assert!(
        !runner.contains("continue_post_turn_queue_command"),
        "post-turn continuation must not rebuild its command by rereading planning authority"
    );

    // plan 19 Q2-2: core offers a route only when exactly one evaluation awaits it; the host routes that
    // state-owned execution and reuses its accepted queue-head projection.
    let native_runtime = fs::read_to_string("src/kernel/native_client_runtime.rs")
        .expect("native client runtime source should load");
    let route = top_level_impl_method_source(&native_runtime, "route_post_turn_continuation");
    let compact_route = rust_code_without_comments_and_literals(&route)
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect::<String>();
    let reducer = fs::read_to_string("src/core/app/conversation_turn_reducer.rs")
        .expect("conversation/turn reducer source should load");
    let step = top_level_impl_method_source(&reducer, "next_post_turn_host_step");
    let compact_step = rust_code_without_comments_and_literals(&step)
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect::<String>();
    assert!(
        compact_route.contains("route_parallel_post_turn_when_allowed(&runtime,")
            && compact_route
                .contains("execution.evaluation.runtime_projection.has_actionable_queue_head()")
            && compact_step.contains(
                "[(session,correlation,execution)]=>Some(PostTurnHostStep::RouteContinuation("
            )
            && compact_step.contains("several=>Some(PostTurnHostStep::SettleWithoutContinuation{"),
        "NativeClientRuntime must route only the exact Core AwaitingRoute correlation and reuse its accepted queue-head projection"
    );
    assert_eq!(
        production_callable_reference_lines(&native_runtime, "continue_post_turn_queue").len(),
        1,
        "the private native runtime may offer an exact post-turn route to the parallel control-plane at most once"
    );
}

#[test]
fn prompt_log_maintenance_runs_only_inside_the_startup_worker() {
    const FORBIDDEN_SYNCHRONOUS_MAINTENANCE_CALLS: &[&str] = &[
        "maintain_prompt_logs_best_effort",
        "maintain_app_server_prompt_logs",
        "clear_app_server_prompt_interaction_records",
        "purge_expired_app_server_prompt_interaction_records",
    ];

    let cli = fs::read_to_string("src/adapter/inbound/cli.rs").expect("CLI source should load");

    let cli_calls = production_call_expression_names(&cli);
    for forbidden in FORBIDDEN_SYNCHRONOUS_MAINTENANCE_CALLS {
        assert!(
            !cli_calls.iter().any(|call| call == forbidden),
            "CLI entrypoints must not perform direct prompt-log storage maintenance: {forbidden}"
        );
    }

    let runner = fs::read_to_string("src/kernel/core_effect_runner.rs")
        .expect("core effect runner source should load");
    let startup_worker_calls =
        named_function_call_expression_names(&runner, "spawn_startup_checks");
    assert!(
        startup_worker_calls
            .iter()
            .any(|call| call == "spawn_effect_completion_worker")
            && startup_worker_calls
                .iter()
                .any(|call| call == "guarded_startup_checks_completion"),
        "prompt-log maintenance and startup checks must be admitted through the background startup worker"
    );

    let startup_service =
        fs::read_to_string("crates/services/src/application/service/startup_service.rs")
            .expect("startup service source should load");
    let startup_checks_calls = named_function_call_expression_names(&startup_service, "run_checks");
    assert!(
        startup_checks_calls
            .iter()
            .any(|call| call == "run_checks_with_local_prerequisites"),
        "production startup checks must use the orchestration path covered by the maintenance/probe order test"
    );
    let guarded_startup_calls =
        named_function_call_expression_names(&runner, "guarded_startup_checks_completion");
    assert!(
        guarded_startup_calls
            .iter()
            .any(|call| call == "catch_redacted_worker_unwind"),
        "startup provider execution must use the shared redacted worker panic boundary"
    );
}

#[test]
fn rust_call_graph_guard_ignores_text_but_follows_indirect_helpers() {
    let text_only_source = r#"
        fn entry() {
            // maintain_prompt_logs_best_effort();
            let _example = "maintain_prompt_logs_best_effort()";
        }
    "#;
    assert!(
        !reachable_callable_expression_names(text_only_source, "entry")
            .iter()
            .any(|call| call == "maintain_prompt_logs_best_effort")
    );

    let indirect_source = r#"
        fn entry() {
            shared_ports();
        }

        fn shared_ports() {
            privacy_helper();
        }

        fn privacy_helper() {
            maintain_prompt_logs_best_effort();
        }
    "#;
    assert!(
        reachable_callable_expression_names(indirect_source, "entry")
            .iter()
            .any(|call| call == "maintain_prompt_logs_best_effort"),
        "call graph inspection must catch synchronous maintenance hidden behind a shared-port helper"
    );

    let method_and_alias_source = r#"
        struct SharedPorts;

        impl SharedPorts {
            fn prepare(&self) {
                let cleanup = maintain_prompt_logs_best_effort;
                cleanup();
            }
        }

        fn entry() {
            SharedPorts.prepare();
        }
    "#;
    assert!(
        reachable_callable_expression_names(method_and_alias_source, "entry")
            .iter()
            .any(|call| call == "maintain_prompt_logs_best_effort"),
        "call graph inspection must catch maintenance reached through a method and function alias"
    );
}

#[test]
fn session_catalog_load_contract_keeps_admission_and_identity_in_core() {
    let request_source =
        fs::read_to_string("src/core/app/request.rs").expect("core request source should load");
    let request_syntax =
        syn::parse_file(&request_source).expect("core request source should parse");

    let load_mode = request_syntax
        .items
        .iter()
        .find_map(|item| match item {
            syn::Item::Enum(item) if item.ident == "SessionCatalogLoadMode" => Some(item),
            _ => None,
        })
        .expect("core request contracts must define SessionCatalogLoadMode");
    assert_eq!(
        load_mode
            .variants
            .iter()
            .map(|variant| variant.ident.to_string())
            .collect::<Vec<_>>(),
        vec!["EnsureLoaded".to_string(), "Refresh".to_string()],
        "catalog load mode must distinguish idempotent ensure from explicit refresh"
    );
    assert!(
        load_mode
            .variants
            .iter()
            .all(|variant| matches!(variant.fields, syn::Fields::Unit)),
        "catalog load modes must remain data-free policy markers"
    );

    let intent_fields = named_struct_fields(&request_syntax, "SessionCatalogLoadIntent");
    assert_eq!(
        intent_fields
            .iter()
            .map(|field| {
                field
                    .ident
                    .as_ref()
                    .expect("catalog intent field should be named")
                    .to_string()
            })
            .collect::<Vec<_>>(),
        vec![
            "mode".to_string(),
            "limit".to_string(),
            "workspace_directory".to_string(),
        ],
        "catalog intent must carry mode and the complete provider target"
    );
    assert!(
        is_named_path_type(&intent_fields[0].ty, "SessionCatalogLoadMode")
            && is_named_path_type(&intent_fields[1].ty, "usize")
            && is_named_path_type(&intent_fields[2].ty, "String"),
        "catalog intent field types must remain mode/usize/String"
    );

    let correlation_fields = named_struct_fields(&request_syntax, "SessionCatalogLoadCorrelation");
    assert_eq!(
        correlation_fields
            .iter()
            .map(|field| {
                field
                    .ident
                    .as_ref()
                    .expect("catalog correlation field should be named")
                    .to_string()
            })
            .collect::<Vec<_>>(),
        vec![
            "generation".to_string(),
            "limit".to_string(),
            "workspace_directory".to_string(),
        ],
        "catalog correlation must bind generation to the complete provider target"
    );
    assert!(
        is_named_path_type(&correlation_fields[0].ty, "u64")
            && is_named_path_type(&correlation_fields[1].ty, "usize")
            && is_named_path_type(&correlation_fields[2].ty, "String"),
        "catalog correlation field types must remain u64/usize/String"
    );
    let correlation = request_syntax
        .items
        .iter()
        .find_map(|item| match item {
            syn::Item::Struct(item) if item.ident == "SessionCatalogLoadCorrelation" => Some(item),
            _ => None,
        })
        .expect("core request contracts must define SessionCatalogLoadCorrelation");
    let correlation_derives_copy = correlation
        .attrs
        .iter()
        .filter(|attribute| attribute.path().is_ident("derive"))
        .any(|attribute| {
            attribute
                .parse_args_with(
                    syn::punctuated::Punctuated::<syn::Path, syn::Token![,]>::parse_terminated,
                )
                .expect("catalog correlation derive should parse")
                .iter()
                .any(|path| path.is_ident("Copy"))
        });
    let correlation_implements_copy = request_syntax.items.iter().any(|item| {
        let syn::Item::Impl(item) = item else {
            return false;
        };
        item.trait_
            .as_ref()
            .is_some_and(|(_, path, _)| path.is_ident("Copy"))
            && is_named_path_type(item.self_ty.as_ref(), "SessionCatalogLoadCorrelation")
    });
    assert!(
        !correlation_derives_copy && !correlation_implements_copy,
        "catalog correlation owns a String target and must not regain Copy semantics"
    );

    let command_source =
        fs::read_to_string("src/core/app/command.rs").expect("core command source should load");
    let command_syntax =
        syn::parse_file(&command_source).expect("core command source should parse");
    let load_command = command_syntax
        .items
        .iter()
        .find_map(|item| match item {
            syn::Item::Enum(item) if item.ident == "AppCommand" => item
                .variants
                .iter()
                .find(|variant| variant.ident == "LoadSessionCatalog"),
            _ => None,
        })
        .expect("AppCommand must retain a catalog-load variant");
    let syn::Fields::Unnamed(load_command_fields) = &load_command.fields else {
        panic!("catalog-load command must wrap one typed intent");
    };
    assert!(
        load_command_fields.unnamed.len() == 1
            && is_named_path_type(
                &load_command_fields
                    .unnamed
                    .first()
                    .expect("one catalog intent field")
                    .ty,
                "SessionCatalogLoadIntent",
            ),
        "AppCommand must carry exactly one SessionCatalogLoadIntent"
    );

    let effect_source =
        fs::read_to_string("src/core/app/effect.rs").expect("core effect source should load");
    let effect_syntax = syn::parse_file(&effect_source).expect("core effect source should parse");
    let load_effect = effect_syntax
        .items
        .iter()
        .find_map(|item| match item {
            syn::Item::Enum(item) if item.ident == "CoreEffect" => item
                .variants
                .iter()
                .find(|variant| variant.ident == "LoadSessionCatalog"),
            _ => None,
        })
        .expect("CoreEffect must retain a catalog-load variant");
    let syn::Fields::Named(load_effect_fields) = &load_effect.fields else {
        panic!("catalog-load effect must use one named correlation field");
    };
    assert!(
        load_effect_fields.named.len() == 1
            && load_effect_fields.named[0]
                .ident
                .as_ref()
                .is_some_and(|ident| ident == "correlation")
            && is_named_path_type(
                &load_effect_fields.named[0].ty,
                "SessionCatalogLoadCorrelation",
            ),
        "CoreEffect must derive provider target data from one full catalog correlation"
    );

    let controller_source = fs::read_to_string("src/core/app/controller.rs")
        .expect("core controller source should load");
    let session_reducer_source = fs::read_to_string("src/core/app/session_reducer.rs")
        .expect("session feature reducer source should load");
    let session_reducer_syntax =
        syn::parse_file(&session_reducer_source).expect("session feature reducer should parse");
    let deferred_catalog_load =
        named_struct_fields(&session_reducer_syntax, "SessionFeatureReducer")
            .into_iter()
            .find(|field| {
                field
                    .ident
                    .as_ref()
                    .is_some_and(|ident| ident == "deferred_catalog_load")
            })
            .expect("SessionFeatureReducer must retain deferred catalog intent");
    assert!(
        is_single_generic_named_type(
            &deferred_catalog_load.ty,
            "Option",
            "SessionCatalogLoadIntent",
        ),
        "deferred catalog work must retain the typed intent, not an uncorrelated tuple"
    );
    let deferred_reads =
        top_level_impl_method_source(&controller_source, "start_deferred_session_reads");
    let compact_deferred_reads = rust_code_without_comments_and_literals(&deferred_reads)
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect::<String>();
    assert!(
        compact_deferred_reads.contains("self.admit_session_catalog_load(intent)")
            && !compact_deferred_reads.contains("self.start_session_catalog_load("),
        "deferred catalog work must re-enter common Core admission instead of bypassing it"
    );
}

#[test]
fn core_session_feature_reducer_owns_only_the_session_lifecycle_slice() {
    let controller_source = fs::read_to_string("src/core/app/controller.rs")
        .expect("core controller source should load");
    let controller_syntax =
        syn::parse_file(&controller_source).expect("core controller source should parse");
    let controller_fields = named_struct_fields(&controller_syntax, "CoreController");
    let session_feature = controller_fields
        .iter()
        .find(|field| {
            field
                .ident
                .as_ref()
                .is_some_and(|ident| ident == "session_feature")
        })
        .expect("CoreController must own one SessionFeatureReducer slice");
    assert!(
        is_named_path_type(&session_feature.ty, "SessionFeatureReducer"),
        "session_feature must be the typed session reducer"
    );
    assert!(
        controller_fields.iter().all(|field| {
            field
                .ident
                .as_ref()
                .is_none_or(|ident| ident != "guarded_session_rename_stream")
        }),
        "the session-rename/turn-stream bridge belongs to the conversation-turn reducer"
    );
    for field in &controller_fields {
        let field_name = field
            .ident
            .as_ref()
            .expect("CoreController field should be named")
            .to_string();
        if field_name == "session_feature" {
            continue;
        }
        assert!(
            !field_name.contains("session"),
            "CoreController session state must live in session_feature; unexpected field: {field_name}"
        );
        for forbidden_type in [
            "SessionCatalogLoadCorrelation",
            "SessionCatalogLoadIntent",
            "SessionRenameCorrelation",
        ] {
            assert!(
                !type_mentions_named_path(&field.ty, forbidden_type),
                "CoreController field {field_name} must not hide session authority type {forbidden_type}"
            );
        }
    }

    let reducer_source = fs::read_to_string("src/core/app/session_reducer.rs")
        .expect("session feature reducer source should load");
    let reducer_syntax =
        syn::parse_file(&reducer_source).expect("session feature reducer should parse");
    let reducer_fields = named_struct_fields(&reducer_syntax, "SessionFeatureReducer")
        .into_iter()
        .map(|field| {
            field
                .ident
                .as_ref()
                .expect("session reducer field should be named")
                .to_string()
        })
        .collect::<HashSet<_>>();
    assert_eq!(
        reducer_fields,
        HashSet::from([
            "next_catalog_load_generation".to_string(),
            "active_catalog_load".to_string(),
            "next_rename_generation".to_string(),
            "active_rename".to_string(),
            "deferred_catalog_load".to_string(),
            // #2804: thread prompts that wait for the catalog read before admission.
            "thread_lookups".to_string(),
        ]),
        "SessionFeatureReducer must remain a cohesive session-only lifecycle slice"
    );
    for forbidden_dependency in [
        "AppState",
        "TurnStreamState",
        "CoreDispatchOutcome",
        "CoreEffect",
        "AppEvent",
    ] {
        assert!(
            !reducer_source.contains(forbidden_dependency),
            "session reducer must return typed reductions instead of mutating another feature: {forbidden_dependency}"
        );
    }
    let production_calls = top_level_impl_method_calls(&controller_source);
    for required_reduction in [
        "reduce_catalog_load",
        "reduce_rename",
        "accept_catalog_completion",
        "accept_rename_completion",
        "active_rename_matches_thread",
        "take_deferred_catalog_load",
        "has_active_rename",
    ] {
        let call_count = production_calls
            .iter()
            .flat_map(|(_, calls, _)| calls)
            .filter(|(called, _)| called == required_reduction)
            .count();
        let expected_count = if required_reduction == "has_active_rename" {
            2 // Admission and kernel lifetime both consult the active rename.
        } else {
            1
        };
        assert_eq!(
            call_count, expected_count,
            "CoreController must call session reducer operation {required_reduction} exactly {expected_count} times in production"
        );
    }
    let catalog_admission =
        top_level_impl_method_source(&controller_source, "admit_session_catalog_load");
    let compact_catalog_admission = rust_code_without_comments_and_literals(&catalog_admission)
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect::<String>();
    assert!(
        compact_catalog_admission.contains(
            "letreduction={letsnapshot=self.shared_snapshot();self.session_feature.reduce_catalog_load(intent,&snapshot.session_catalog)};matchreduction"
        ),
        "catalog admission must drop its read snapshot before AppState copy-on-write mutation"
    );
    let reduce_catalog_load = inherent_impl_methods(
        &reducer_syntax,
        "SessionFeatureReducer",
        "reduce_catalog_load",
    );
    let [reduce_catalog_load] = reduce_catalog_load.as_slice() else {
        panic!("SessionFeatureReducer must define one reduce_catalog_load method");
    };
    let reduction_inputs = reduce_catalog_load
        .sig
        .inputs
        .iter()
        .filter_map(|argument| match argument {
            syn::FnArg::Receiver(_) => None,
            syn::FnArg::Typed(argument) => Some(argument),
        })
        .collect::<Vec<_>>();
    assert!(
        matches!(
            reduction_inputs.as_slice(),
            [intent, current_catalog]
                if is_named_path_type(&intent.ty, "SessionCatalogLoadIntent")
                    && matches!(
                        current_catalog.ty.as_ref(),
                        syn::Type::Reference(reference)
                            if reference.mutability.is_none()
                                && is_named_path_type(
                                    reference.elem.as_ref(),
                                    "SessionCatalogSnapshot",
                                )
                    )
        ),
        "catalog admission policy must receive the typed intent and read-only catalog slice"
    );

    let production_controller = production_lines(&controller_source)
        .into_iter()
        .map(|line| line.text)
        .collect::<Vec<_>>()
        .join("\n");
    let compact_controller = rust_code_without_comments_and_literals(&production_controller)
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect::<String>();
    for forbidden_constructor in [
        "SessionCatalogLoadCorrelation::new(",
        "SessionRenameCorrelation::new(",
    ] {
        assert!(
            !compact_controller.contains(forbidden_constructor),
            "only SessionFeatureReducer may mint session correlations: {forbidden_constructor}"
        );
    }
    let handle_input_inner = top_level_impl_method_source(&controller_source, "handle_input_inner");
    let compact_handle_input = rust_code_without_comments_and_literals(&handle_input_inner)
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect::<String>();
    for (acceptance_gate, state_mutation) in [
        (
            "accept_catalog_completion(&correlation)",
            "state.apply_session_catalog_result(result)",
        ),
        (
            "accept_rename_completion(&correlation)",
            "state.apply_session_rename(&correlation.request)",
        ),
    ] {
        let gate_position = compact_handle_input
            .find(acceptance_gate)
            .unwrap_or_else(|| panic!("missing session completion gate: {acceptance_gate}"));
        let mutation_position = compact_handle_input
            .find(state_mutation)
            .unwrap_or_else(|| panic!("missing gated session state mutation: {state_mutation}"));
        assert!(
            gate_position < mutation_position,
            "session completion gate {acceptance_gate} must run before {state_mutation}"
        );
    }
    let app_module =
        fs::read_to_string("src/core/app/mod.rs").expect("core app module source should load");
    assert!(
        app_module.contains("mod session_reducer;")
            && !app_module.contains("pub mod session_reducer;")
            && !app_module.contains("pub use session_reducer"),
        "the mutable session reducer must remain private to core/app"
    );
}

#[test]
fn core_conversation_turn_feature_reducer_owns_one_correlated_lifecycle_slice() {
    let controller_source = fs::read_to_string("src/core/app/controller.rs")
        .expect("core controller source should load");
    let controller_syntax =
        syn::parse_file(&controller_source).expect("core controller source should parse");
    let controller_fields = named_struct_fields(&controller_syntax, "CoreController");
    let conversation_turn = controller_fields
        .iter()
        .find(|field| {
            field
                .ident
                .as_ref()
                .is_some_and(|ident| ident == "conversation_turn")
        })
        .expect("CoreController must own one ConversationTurnFeatureReducer slice");
    assert!(
        is_named_path_type(&conversation_turn.ty, "ConversationTurnFeatureReducer"),
        "conversation_turn must be the typed conversation/turn reducer"
    );

    // plan 18 K2-2: generations and the conversation load procedure span all threads; the
    // per-thread turn state lives in one ThreadSession. plan 18 Q5-2c: the sessions live in one
    // map, and the viewed slot is a key of that map.
    let reducer_authority_fields = [
        "sessions",
        "next_conversation_load_generation",
        "in_flight_conversation_load",
        "deferred_conversation_load",
        "next_turn_submission_generation",
        "next_post_turn_evaluation_generation",
        "next_stop_request_generation",
        "next_turn_steer_generation",
        "next_approval_decision_generation",
        // plan 18 K2-3: the one serial review persistence queue.
        "approval_review_persistence",
        // plan 18 K2-4: the background thread activity last published to the client.
        "published_thread_activity",
        // plan 18 K4-4: the turns of those threads at the last publish, with the operation of each turn.
        "published_thread_turns",
        // plan 19 Q3-2: the kernel records the host drains after every dispatch.
        "kernel_records",
        // plan 18 K4-4b: the recorded commands that wait for the completion of their effect.
        "command_operations",
        // plan 18 Q5-1: the policy for the number of conversation turns that run together.
        "turn_concurrency",
    ];
    let thread_session_fields = [
        "turn_stream_state",
        "conversation_runtime",
        "guarded_session_rename_stream",
        "post_turn_continuation_gate",
        "active_stop_request",
        "active_turn_steer",
        // plan 18 K1-4: evaluation inputs. plan 19 Q2-1: the post-turn phase lives in the runtime authority.
        "post_turn_messages",
        // plan 18 K1-5: turn options for the follow-up turn the host submits.
        "turn_options",
        // plan 18 K4-4: the operation of the command that submitted the current turn.
        "op_id",
        // #2796: the turn whose approval review persistence failure this thread reports.
        "approval_review_turn",
        // plan 18 Q5-3: whether this thread holds the one auto-follow lane.
        "holds_auto_follow_lane",
    ];
    let forbidden_root_fields = [
        "turn_stream_state",
        "conversation_runtime",
        "guarded_session_rename_stream",
        "next_conversation_load_generation",
        "in_flight_conversation_load",
        "deferred_conversation_load",
        "next_turn_submission_generation",
        "active_turn_submission",
        "next_post_turn_evaluation_generation",
        "post_turn_continuation_gate",
        "in_flight_post_turn_evaluation",
        "next_stop_request_generation",
        "active_stop_request",
        "next_turn_steer_generation",
        "active_turn_steer",
        "next_approval_decision_generation",
        "active_approval_decision",
        "approval_review_persistence",
    ];
    for field in &controller_fields {
        let field_name = field
            .ident
            .as_ref()
            .expect("CoreController field should be named")
            .to_string();
        assert!(
            field_name == "conversation_turn"
                || !forbidden_root_fields.contains(&field_name.as_str()),
            "conversation/turn authority must live in conversation_turn; unexpected root field: {field_name}"
        );
        if field_name == "conversation_turn" {
            continue;
        }
        for forbidden_type in [
            "TurnStreamState",
            "ConversationLoadCorrelation",
            "TurnSubmissionCorrelation",
            "StopRequestCorrelation",
            "TurnSteerCorrelation",
            "ApprovalDecisionCorrelation",
            "PostTurnEvaluationCorrelation",
            "ActiveStopRequest",
            "ActiveTurnSteer",
            "ActiveApprovalDecision",
            "ActivePostTurnEvaluation",
        ] {
            assert!(
                !type_mentions_named_path(&field.ty, forbidden_type),
                "CoreController field {field_name} must not hide conversation/turn authority type {forbidden_type}"
            );
        }
    }

    let reducer_source = fs::read_to_string("src/core/app/conversation_turn_reducer.rs")
        .expect("conversation/turn feature reducer source should load");
    let reducer_syntax =
        syn::parse_file(&reducer_source).expect("conversation/turn reducer should parse");
    let reducer_fields = named_struct_fields(&reducer_syntax, "ConversationTurnFeatureReducer")
        .into_iter()
        .map(|field| {
            field
                .ident
                .as_ref()
                .expect("conversation/turn reducer field should be named")
                .to_string()
        })
        .collect::<HashSet<_>>();
    assert_eq!(
        reducer_fields,
        reducer_authority_fields
            .into_iter()
            .map(str::to_string)
            .collect::<HashSet<_>>(),
        "ConversationTurnFeatureReducer must remain one cohesive correlated lifecycle slice"
    );
    let reducer_struct_fields = named_struct_fields(&reducer_syntax, "ThreadSession");
    assert_eq!(
        reducer_struct_fields
            .iter()
            .map(|field| {
                field
                    .ident
                    .as_ref()
                    .expect("thread session field should be named")
                    .to_string()
            })
            .collect::<HashSet<_>>(),
        thread_session_fields
            .into_iter()
            .map(str::to_string)
            .collect::<HashSet<_>>(),
        "ThreadSession must hold exactly the per-thread turn state"
    );
    let runtime_authority = reducer_struct_fields
        .iter()
        .find(|field| {
            field
                .ident
                .as_ref()
                .is_some_and(|ident| ident == "conversation_runtime")
        })
        .expect("conversation reducer must own one runtime authority");
    assert!(
        is_named_path_type(&runtime_authority.ty, "ConversationRuntimeAuthority"),
        "active-turn, approval, auto-follow, and post-turn authority must share one typed runtime owner"
    );
    let continuation_gate = reducer_struct_fields
        .iter()
        .find(|field| {
            field
                .ident
                .as_ref()
                .is_some_and(|ident| ident == "post_turn_continuation_gate")
        })
        .expect("conversation reducer must own the worker cancellation gate");
    assert!(
        is_named_path_type(&continuation_gate.ty, "PostTurnContinuationGate"),
        "the physical worker permit must remain beside the semantic post-turn authority"
    );
    let runtime_authority_source = fs::read_to_string("src/core/app/conversation_runtime.rs")
        .expect("conversation runtime authority source should load");
    let runtime_authority_syntax = syn::parse_file(&runtime_authority_source)
        .expect("conversation runtime authority source should parse");
    let runtime_fields =
        named_struct_fields(&runtime_authority_syntax, "ConversationRuntimeAuthority");
    assert!(
        matches!(
            runtime_fields.as_slice(),
            [snapshot, post_turn]
                if snapshot.ident.as_ref().is_some_and(|ident| ident == "snapshot")
                    && is_named_path_type(&snapshot.ty, "ConversationRuntimeSnapshot")
                    && post_turn.ident.as_ref().is_some_and(|ident| ident == "post_turn")
                    && is_named_path_type(&post_turn.ty, "PostTurnState")
        ),
        "ConversationRuntimeAuthority must retain one semantic snapshot plus one post-turn state (plan 19 Q2-1)"
    );
    let production_reducer = production_source_before_inline_tests(&reducer_source);
    for forbidden_dependency in [
        "AppState",
        "PlanningRuntimeCoordinator",
        "SessionFeatureReducer",
        "CoreController",
        "CoreDispatchOutcome",
        "CoreEffect",
        "AppEvent",
        "NativeTuiApp",
        "crate::adapter",
        "crate::application",
    ] {
        assert!(
            !production_reducer.contains(forbidden_dependency),
            "conversation/turn reducer must return typed reductions instead of mutating another feature: {forbidden_dependency}"
        );
    }
    for item in &reducer_syntax.items {
        let syn::Item::Impl(item_impl) = item else {
            continue;
        };
        if type_is_simple_path(
            item_impl.self_ty.as_ref(),
            &["ConversationTurnFeatureReducer"],
        ) && item_impl.trait_.as_ref().is_some_and(|(_, path, _)| {
            path.segments
                .last()
                .is_some_and(|segment| segment.ident == "DerefMut")
        }) {
            panic!("ConversationTurnFeatureReducer must not expose state through DerefMut");
        }
        if item_impl.trait_.is_some()
            || !type_is_simple_path(
                item_impl.self_ty.as_ref(),
                &["ConversationTurnFeatureReducer"],
            )
        {
            continue;
        }
        for item in &item_impl.items {
            let syn::ImplItem::Fn(method) = item else {
                continue;
            };
            if matches!(method.vis, syn::Visibility::Inherited) {
                continue;
            }
            let signature_mentions_stream_state = method.sig.inputs.iter().any(|argument| {
                matches!(
                    argument,
                    syn::FnArg::Typed(argument)
                        if type_mentions_named_path(argument.ty.as_ref(), "TurnStreamState")
                )
            }) || matches!(
                &method.sig.output,
                syn::ReturnType::Type(_, ty)
                    if type_mentions_named_path(ty.as_ref(), "TurnStreamState")
            );
            assert!(
                !signature_mentions_stream_state,
                "public reducer method {} must expose typed transitions, not raw TurnStreamState",
                method.sig.ident
            );
        }
    }

    let production_controller = production_source_before_inline_tests(&controller_source);
    let production_controller_syntax = syn::parse_file(&production_controller)
        .expect("production Core controller source should parse");
    for item in &production_controller_syntax.items {
        let syn::Item::Struct(item_struct) = item else {
            continue;
        };
        let syn::Fields::Named(fields) = &item_struct.fields else {
            continue;
        };
        for field in &fields.named {
            if item_struct.ident == "CoreController"
                && field
                    .ident
                    .as_ref()
                    .is_some_and(|ident| ident == "conversation_turn")
            {
                continue;
            }
            for forbidden_type in [
                "TurnStreamState",
                "ConversationLoadCorrelation",
                "TurnSubmissionCorrelation",
                "StopRequestCorrelation",
                "TurnSteerCorrelation",
                "ApprovalDecisionCorrelation",
                "PostTurnEvaluationCorrelation",
                "ActiveStopRequest",
                "ActiveTurnSteer",
                "ActiveApprovalDecision",
                "ActivePostTurnEvaluation",
                "ConversationRuntimeAuthority",
                "PostTurnContinuationGate",
            ] {
                assert!(
                    !type_mentions_named_path(&field.ty, forbidden_type),
                    "production controller struct {} must not hide lifecycle authority type {forbidden_type}",
                    item_struct.ident
                );
            }
        }
    }
    let compact_controller = rust_code_without_comments_and_literals(&production_controller)
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect::<String>();
    for forbidden_constructor in [
        "ConversationLoadCorrelation::new(",
        "TurnSubmissionCorrelation::new(",
        "StopRequestCorrelation::new(",
        "TurnSteerCorrelation::new(",
        "ApprovalDecisionCorrelation::new(",
        "PostTurnEvaluationCorrelation::new(",
    ] {
        assert!(
            !compact_controller.contains(forbidden_constructor),
            "only ConversationTurnFeatureReducer may mint lifecycle correlations: {forbidden_constructor}"
        );
    }
    struct LifecycleStructLiteralVisitor {
        forbidden: HashSet<&'static str>,
        found: Vec<String>,
    }
    impl<'ast> Visit<'ast> for LifecycleStructLiteralVisitor {
        fn visit_expr_struct(&mut self, expression: &'ast syn::ExprStruct) {
            if expression
                .path
                .segments
                .last()
                .is_some_and(|segment| self.forbidden.contains(segment.ident.to_string().as_str()))
            {
                self.found.push(
                    expression
                        .path
                        .segments
                        .iter()
                        .map(|segment| segment.ident.to_string())
                        .collect::<Vec<_>>()
                        .join("::"),
                );
            }
            visit::visit_expr_struct(self, expression);
        }
    }
    let mut lifecycle_literals = LifecycleStructLiteralVisitor {
        forbidden: HashSet::from([
            "ConversationLoadCorrelation",
            "TurnSubmissionCorrelation",
            "StopRequestCorrelation",
            "TurnSteerCorrelation",
            "ApprovalDecisionCorrelation",
            "PostTurnEvaluationCorrelation",
        ]),
        found: Vec::new(),
    };
    lifecycle_literals.visit_file(&production_controller_syntax);
    assert!(
        lifecycle_literals.found.is_empty(),
        "CoreController must not mint lifecycle correlations through struct literals: {:?}",
        lifecycle_literals.found
    );

    let production_calls = top_level_impl_method_calls(&controller_source);
    for required_reduction in [
        "admit_conversation_load",
        "reduce_conversation_invalidation",
        "complete_conversation_load",
        "admit_turn_submission",
        "admit_stop_request",
        "complete_stop_request",
        "admit_turn_steer",
        "complete_turn_steer",
        "admit_approval_decision",
        "complete_approval_decision",
        "admit_post_turn_evaluation",
        "complete_post_turn_evaluation",
        "apply_correlated_turn_stream_event",
        "reduce_session_rename_projection",
    ] {
        let call_count = production_calls
            .iter()
            .flat_map(|(_, calls, _)| calls)
            .filter(|(called, _)| called == required_reduction)
            .count();
        assert_eq!(
            call_count, 1,
            "CoreController must route major lifecycle operation {required_reduction} through the feature reducer exactly once"
        );
    }
    let handle_input_inner = top_level_impl_method_source(&controller_source, "handle_input_inner");
    let compact_handle_input = rust_code_without_comments_and_literals(&handle_input_inner)
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect::<String>();
    for (acceptance_gate, root_mutation) in [
        (
            "complete_conversation_load(&correlation,loaded_stream_identity)",
            "state.apply_conversation_result(result)",
        ),
        (
            "complete_post_turn_evaluation(&correlation,execution.as_ref())",
            "planning.accept_post_turn_worker_panel(execution.as_ref())",
        ),
    ] {
        let gate_position = compact_handle_input
            .find(acceptance_gate)
            .unwrap_or_else(|| {
                panic!("missing conversation/turn completion gate: {acceptance_gate}")
            });
        let mutation_position = compact_handle_input
            .find(root_mutation)
            .unwrap_or_else(|| panic!("missing gated root mutation: {root_mutation}"));
        assert!(
            gate_position < mutation_position,
            "feature reducer completion gate {acceptance_gate} must run before {root_mutation}"
        );
    }

    let app_module =
        fs::read_to_string("src/core/app/mod.rs").expect("core app module source should load");
    assert!(
        app_module.contains("mod conversation_turn_reducer;")
            && !app_module.contains("pub mod conversation_turn_reducer;")
            && !app_module.contains("pub use conversation_turn_reducer"),
        "the mutable conversation/turn reducer must remain private to core/app"
    );
}

#[test]
fn core_controller_owns_exactly_eight_private_typed_feature_slices() {
    let controller_source = fs::read_to_string("src/core/app/controller.rs")
        .expect("core controller source should load");
    let app_module_source =
        fs::read_to_string("src/core/app/mod.rs").expect("core app module source should load");
    let reducer_sources = core_feature_reducer_sources();

    verify_core_feature_reducer_contract(&controller_source, &app_module_source, &reducer_sources)
        .unwrap_or_else(|error| panic!("Core feature reducer contract violated: {error}"));
}

#[test]
fn core_feature_reducer_analyzer_rejects_raw_writers_without_test_fixture_noise() {
    let controller_source = fs::read_to_string("src/core/app/controller.rs")
        .expect("core controller source should load");
    let app_module_source =
        fs::read_to_string("src/core/app/mod.rs").expect("core app module source should load");
    let reducer_sources = core_feature_reducer_sources();

    let raw_controller = controller_source.replacen(
        "state: AppState,",
        "state: AppState,\n    next_escaped_generation: u64,",
        1,
    );
    let error =
        verify_core_feature_reducer_contract(&raw_controller, &app_module_source, &reducer_sources)
            .expect_err("a raw root generation writer must be rejected");
    assert!(
        error.contains("exactly the eight typed private slices"),
        "unexpected controller analyzer error: {error}"
    );

    let mut public_field_sources = reducer_sources.clone();
    let startup = public_field_sources
        .get_mut("startup_reducer")
        .expect("startup reducer fixture should exist");
    let field_name = first_named_struct_field_name(startup, "StartupFeatureReducer")
        .expect("startup reducer should retain an authority field");
    *startup = startup.replacen(
        &format!("    {field_name}:"),
        &format!("    pub(super) {field_name}:"),
        1,
    );
    let error = verify_core_feature_reducer_contract(
        &controller_source,
        &app_module_source,
        &public_field_sources,
    )
    .expect_err("a visible reducer authority field must be rejected");
    assert!(
        error.contains("authority fields must remain private"),
        "unexpected reducer visibility analyzer error: {error}"
    );

    let mut forbidden_dependency_sources = reducer_sources.clone();
    forbidden_dependency_sources
        .get_mut("read_model_reducer")
        .expect("read-model reducer fixture should exist")
        .push_str(
            "\nfn escaped_dependency(_: crate::application::service::PlanningServices, _: AppEvent) {}\n",
        );
    let error = verify_core_feature_reducer_contract(
        &controller_source,
        &app_module_source,
        &forbidden_dependency_sources,
    )
    .expect_err("a reducer dependency on application or AppEvent must be rejected");
    assert!(
        error.contains("forbidden dependency"),
        "unexpected reducer dependency analyzer error: {error}"
    );

    let mut harmless_fixture_sources = reducer_sources.clone();
    harmless_fixture_sources
        .get_mut("read_model_reducer")
        .expect("read-model reducer fixture should exist")
        .push_str(
            r#"
const ARCHITECTURE_EXAMPLE: &str = "crate::application::service::PlanningServices AppEvent";
#[cfg(test)]
mod architecture_fixture {
    use crate::application::service::PlanningServices;
    use super::super::AppEvent;
    fn fixture(_: PlanningServices, _: AppEvent) {}
}
"#,
        );
    verify_core_feature_reducer_contract(
        &controller_source,
        &app_module_source,
        &harmless_fixture_sources,
    )
    .expect("comments, strings, and test-only fixtures must not create reducer false positives");
}

#[test]
fn conversation_turn_runtime_authority_match_is_ast_exhaustive() {
    let update_source =
        fs::read_to_string("src/core/app/turn_stream.rs").expect("turn stream source should load");
    let reducer_source = fs::read_to_string("src/core/app/conversation_turn_reducer.rs")
        .expect("conversation/turn reducer source should load");

    verify_turn_stream_authority_match_contract(&update_source, &reducer_source)
        .unwrap_or_else(|error| panic!("TurnStreamUpdate authority match violated: {error}"));
}

#[test]
fn conversation_turn_runtime_authority_match_analyzer_rejects_silent_variants() {
    let update_source =
        fs::read_to_string("src/core/app/turn_stream.rs").expect("turn stream source should load");
    let reducer_source = fs::read_to_string("src/core/app/conversation_turn_reducer.rs")
        .expect("conversation/turn reducer source should load");

    let wildcard_reducer =
        reducer_source.replacen("TurnStreamUpdate::AttachmentObserved { .. }", "_", 1);
    let error = verify_turn_stream_authority_match_contract(&update_source, &wildcard_reducer)
        .expect_err("a wildcard authority arm must be rejected");
    assert!(
        error.contains("wildcard patterns are forbidden"),
        "unexpected TurnStreamUpdate wildcard analyzer error: {error}"
    );

    let guarded_reducer = reducer_source.replacen(
        "TurnStreamUpdate::TurnStarted { turn_id, .. } =>",
        "TurnStreamUpdate::TurnStarted { turn_id, .. } if true =>",
        1,
    );
    let error = verify_turn_stream_authority_match_contract(&update_source, &guarded_reducer)
        .expect_err("a guarded authority arm must be rejected");
    assert!(
        error.contains("must not use a match guard"),
        "unexpected TurnStreamUpdate guard analyzer error: {error}"
    );

    let expanded_updates = update_source.replacen(
        "pub enum TurnStreamUpdate {",
        "pub enum TurnStreamUpdate {\n    UnsettledAuthority,",
        1,
    );
    let error = verify_turn_stream_authority_match_contract(&expanded_updates, &reducer_source)
        .expect_err("a newly silent TurnStreamUpdate variant must be rejected");
    assert!(
        error.contains("must exactly cover the enum"),
        "unexpected TurnStreamUpdate coverage analyzer error: {error}"
    );
}

#[test]
fn planning_runtime_projection_refreshes_enter_through_core_runtime() {
    let core_controller = fs::read_to_string("src/core/app/controller.rs").unwrap();
    let planning_reducer = fs::read_to_string("src/core/app/planning_reducer.rs").unwrap();
    assert!(
        core_controller.contains("planning: PlanningFeatureReducer")
            && planning_reducer.contains("runtime_refresh: PlanningRuntimeCoordinator"),
        "CoreController must delegate planning runtime generation and active-correlation ownership to its planning feature reducer"
    );
    assert!(
        !core_controller.contains("next_planning_runtime_refresh_generation:")
            && !core_controller.contains(
                "active_planning_runtime_refresh: Option<PlanningRuntimeRefreshCorrelation>",
            ),
        "CoreController must not restore raw planning runtime generation or active-correlation fields"
    );
    assert!(
        !core_controller.contains(".settle_workspace(")
            && core_controller.contains(".restart_runtime_refresh_if_matches(")
            && planning_reducer.contains(".restart_if_matches("),
        "planning projection writers must supersede and replace, never settle, an exact refresh operation"
    );
    let effect_runner = fs::read_to_string("src/kernel/core_effect_runner.rs").unwrap();
    assert!(
        effect_runner.contains(".inspect_runtime_projection(")
            && !effect_runner.contains(".has_planning_workspace("),
        "the Core planning refresh worker must use one coherent inspection use case"
    );
}

#[test]
fn planning_reset_enters_through_one_core_owned_async_coordinator() {
    let core_controller = fs::read_to_string("src/core/app/controller.rs").unwrap();
    let planning_reducer = fs::read_to_string("src/core/app/planning_reducer.rs").unwrap();
    assert!(
        core_controller.contains("planning: PlanningFeatureReducer")
            && planning_reducer
                .contains("workspace_operations: PlanningWorkspaceOperationCoordinator")
            && core_controller.contains(".begin_workspace_operation(intent)")
            && core_controller.contains(".accept_workspace_operation(&correlation)")
            && planning_reducer.contains(".begin(intent)")
            && planning_reducer.contains(".accept(correlation)")
            && core_controller.contains("correlation.reset_target() == Some(snapshot.target)")
            && core_controller.contains("PlanningWorkspaceOperationKind::StageSimpleDraft")
            && core_controller.contains("PlanningWorkspaceOperationKind::StageEditor")
            && core_controller.contains("PlanningWorkspaceOperationKind::MutateEditor")
            && core_controller.contains("AppCommand::MutatePlanningEditor")
            && core_controller.contains("PlanningWorkspaceOperationKind::LoadSimpleEditor")
            && core_controller.contains("PlanningWorkspaceOperationKind::PromoteSimpleDraft"),
        "CoreController must delegate reset and simple-authoring admission plus exact settlement to one coordinator"
    );
    let coordinator = fs::read_to_string("src/core/app/planning_workspace.rs").unwrap();
    for required in [
        "PlanningWorkspaceOperationAdmission::Coalesced",
        "PlanningWorkspaceOperationAdmission::Busy",
        "PlanningEditorSessionIdentity",
        "PlanningEditorStageTarget",
        "PlanningEditorMutationIdentity",
        "PlanningEditorMutationRequest",
        "StageEditor",
        "MutateEditor",
        "LoadSimpleEditor",
        "PromoteSimpleDraft",
        "checked_add(1)",
    ] {
        assert!(
            coordinator.contains(required),
            "planning workspace coordinator is missing contract: {required}"
        );
    }
    for forbidden in [
        "VecDeque",
        "cancel(",
        "actor",
        "saving…",
        "promoting…",
        "planning editor save",
        "planning editor promotion",
    ] {
        assert!(
            !coordinator.contains(forbidden),
            "planning workspace coordinator must not add queue/actor/cancellation machinery: {forbidden}"
        );
    }

    let effect_runner = fs::read_to_string("src/kernel/core_effect_runner.rs").unwrap();
    let reset_worker = effect_runner
        .split_once("fn spawn_planning_workspace_reset(")
        .and_then(|(_, body)| body.split_once("fn spawn_simple_planning_draft_stage("))
        .map(|(body, _)| body)
        .expect("planning reset worker should have a bounded source body");
    assert!(
        reset_worker.contains("spawn_effect_completion_worker(")
            && reset_worker.contains("catch_redacted_worker_unwind")
            && reset_worker.contains("PlanningWorkspaceResetCompleted"),
        "planning reset provider I/O and redacted panic conversion must stay in the Core effect worker"
    );
    for required in [
        "fn spawn_simple_planning_draft_stage(",
        "fn spawn_planning_editor_stage(",
        "fn spawn_planning_editor_mutation(",
        "fn spawn_simple_planning_editor_load(",
        "fn spawn_simple_planning_draft_promotion(",
        "PlanningSimpleDraftStaged",
        "PlanningEditorStaged",
        "PlanningEditorMutationCompleted",
        "PlanningSimpleEditorLoaded",
        "PlanningSimpleDraftPromoted",
        "planning simple draft stage worker panicked",
        "planning editor stage worker panicked",
        "planning editor mutation worker panicked",
        "planning simple editor load worker panicked",
        "planning simple draft promotion worker panicked",
    ] {
        assert!(
            effect_runner.contains(required),
            "simple authoring effect runner is missing typed async contract: {required}"
        );
    }
    assert!(
        effect_runner.contains(
            "fn simple_draft_stage_dispatch_returns_within_300ms_while_provider_stays_gated()"
        ) && effect_runner.contains(
            "fn planning_editor_stage_dispatch_is_non_blocking_and_exact_duplicates_coalesce()"
        ) && effect_runner.contains(
            "fn planning_editor_stage_runner_rejects_wrong_operation_target_session_and_draft()"
        ) && effect_runner.contains(
            "fn planning_editor_mutation_rejects_every_identity_mismatch_before_provider_io()"
        ) && effect_runner.contains(
            "fn planning_editor_mutation_dispatch_is_non_blocking_and_coordinates_duplicates()"
        ) && effect_runner.contains(
            "fn planning_editor_stage_worker_panic_is_redacted_and_reopens_admission()"
        ) && effect_runner.contains(
            "fn planning_editor_save_and_promote_panics_are_redacted_once_and_reopen_admission()"
        ) && effect_runner.contains(
            "fn simple_editor_worker_panic_returns_one_redacted_completion_and_reopens_admission()"
        ) && effect_runner
            .contains("fn mismatched_simple_authoring_source_session_never_calls_the_provider()"),
        "simple authoring workers must prove bounded dispatch, fail-closed source identity, and panic settlement"
    );
}

#[test]
fn planning_workspace_ast_guard_rejects_all_callable_forms_and_ignored_busy_results() {
    for callable_name in [
        "reset_workspace",
        "stage_simple_mode_draft",
        "stage_manual_editor_session",
        "stage_detail_doc_editor_session",
        "stage_queue_idle_prompt_editor_session",
        "load_manual_editor_session",
        "promote_staged_draft",
        "save_draft_editor_files",
        "promote_draft_editor_files",
    ] {
        let text_only = format!(
            r#"
                fn sample() {{
                    // PlanningWorkspaceUseCases::{callable_name}(...)
                    let _copy = "{callable_name}";
                    stringify!("{callable_name}");
                }}

                #[cfg(test)]
                fn test_only(service: &PlanningWorkspaceUseCases) {{
                    invoke!(PlanningWorkspaceUseCases::{callable_name});
                    service.{callable_name}();
                }}
            "#
        );
        assert!(
            production_callable_reference_lines(&text_only, callable_name).is_empty(),
            "comments, literals, and cfg(test) references must not create a production violation for {callable_name}"
        );

        for callable_source in [
            format!(
                "fn sample(service: &PlanningWorkspaceUseCases) {{ service.{callable_name}(); }}"
            ),
            format!(
                "fn sample(service: &PlanningWorkspaceUseCases) {{ PlanningWorkspaceUseCases::{callable_name}(service); }}"
            ),
            format!(
                "fn sample() {{ let callable = PlanningWorkspaceUseCases::{callable_name}; use_it(callable); }}"
            ),
            format!("fn sample() {{ invoke!(PlanningWorkspaceUseCases::{callable_name}); }}"),
        ] {
            assert!(
                !production_callable_reference_lines(&callable_source, callable_name).is_empty(),
                "method, UFCS, function-pointer, path, and macro-token references must be detected for {callable_name}: {callable_source}"
            );
        }
    }

    let guarded = r#"
        impl App {
            fn mutate(&mut self) {
                if self
                    .planning_workspace_operation_blocks_direct_mutation()
                {
                    return;
                }
                self.application.planning().workspace().save();
            }
        }
    "#;
    let guarded_methods = top_level_impl_method_calls(guarded);
    assert_eq!(guarded_methods.len(), 1);
    assert!(guarded_methods[0].2);

    for bypass in [
        r#"
            impl App {
                fn mutate(&mut self) {
                    self.planning_workspace_operation_blocks_direct_mutation();
                    self.application.planning().workspace().save();
                }
            }
        "#,
        r#"
            impl App {
                fn mutate(&mut self) {
                    if self.planning_workspace_operation_blocks_direct_mutation() {
                        observe_only();
                    }
                    self.application.planning().workspace().save();
                }
            }
        "#,
        r#"
            impl App {
                fn mutate(&mut self) {
                    self.application.planning().workspace().save();
                    if self.planning_workspace_operation_blocks_direct_mutation() {
                        return;
                    }
                }
            }
        "#,
    ] {
        let methods = top_level_impl_method_calls(bypass);
        assert_eq!(methods.len(), 1);
        assert!(
            !methods[0].2,
            "ignored, non-returning, or late busy guards must not satisfy the boundary"
        );
    }
}

#[test]
fn planning_queue_owns_cancellation_authority_transaction() {
    let use_cases = fs::read_to_string(
        repo_root().join("crates/services/src/application/service/planning/use_cases.rs"),
    )
    .expect("planning use-case source should load");
    let production_source = production_lines(&use_cases)
        .into_iter()
        .map(|line| line.text)
        .collect::<Vec<_>>()
        .join("\n");
    for required_method in [
        "pub fn execute_cancellation_transaction(",
        "pub fn load_coherent_authority(",
    ] {
        assert!(
            production_source.contains(required_method),
            "PlanningQueueUseCases must own queue cancellation and coherent authority readback through {required_method}"
        );
    }
}

#[test]
fn narrow_planning_parallel_projection_remains_a_state_fixture() {
    let state_source = fs::read_to_string(repo_root().join("src/core/app/controller/state.rs"))
        .expect("core app state source should load");
    let syntax = syn::parse_file(&state_source).expect("AppState source must parse");
    let projection = syntax
        .items
        .iter()
        .filter_map(|item| match item {
            syn::Item::Impl(owner)
                if type_is_simple_path(owner.self_ty.as_ref(), &["AppState"]) =>
            {
                Some(owner)
            }
            _ => None,
        })
        .flat_map(|owner| &owner.items)
        .find_map(|item| match item {
            syn::ImplItem::Fn(method)
                if method.sig.ident == "revisioned_planning_parallel_projection" =>
            {
                Some(method)
            }
            _ => None,
        })
        .expect("the narrow state fixture should be retained");
    assert!(
        attributes_are_test_only(&projection.attrs),
        "the retired terminal projection must not be a production API"
    );
    let state_method = projection.block.to_token_stream().to_string();
    let compact_state_method = state_method
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect::<String>();
    for required in [
        "RevisionedPlanningParallelProjection{",
        "revision:self.current.revision",
        "planning_parallel:self.current.planning_parallel.clone()",
    ] {
        assert!(
            compact_state_method.contains(required),
            "AppState must construct the narrow projection directly: {required}"
        );
    }
    for forbidden in [
        "snapshot(",
        "AppSnapshot",
        "self.startup",
        "self.session_catalog",
        "self.conversation",
    ] {
        assert!(
            !compact_state_method.contains(forbidden),
            "the narrow AppState projection must not materialize unrelated state: {forbidden}"
        );
    }
}

#[test]
fn core_dispatch_snapshots_share_one_copy_on_write_authority() {
    let state_source = fs::read_to_string(repo_root().join("src/core/app/controller/state.rs"))
        .expect("core app state source should load");
    assert!(
        state_source.contains("current: Arc<AppSnapshot>"),
        "AppState must keep one shared AppSnapshot authority"
    );
    assert!(
        state_source.contains("Arc::make_mut(&mut self.current)"),
        "AppState mutations must copy on write so retained dispatch snapshots stay immutable"
    );
    for duplicate_authority in [
        "startup: StartupState",
        "session_catalog: SessionCatalogState",
        "conversation: ConversationState",
        "cached_snapshot",
        "snapshot_cache",
    ] {
        assert!(
            !state_source.contains(duplicate_authority),
            "AppState must not retain a second full snapshot authority: {duplicate_authority}"
        );
    }

    let controller_source = fs::read_to_string(repo_root().join("src/core/app/controller.rs"))
        .expect("core controller source should load");
    let production_controller = production_lines(&controller_source)
        .into_iter()
        .map(|line| line.text)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        production_controller.contains("pub snapshot: Arc<AppSnapshot>"),
        "dispatch outcomes must expose the exact shared snapshot for their transition"
    );
    assert_eq!(
        production_controller
            .matches("self.state.snapshot()")
            .count(),
        1,
        "only the explicit owned snapshot() pull may deep-clone AppState"
    );
    assert!(
        !production_controller.contains("self.snapshot()"),
        "dispatch construction and helpers must use shared_snapshot() instead of an owned snapshot"
    );

    let event_source = fs::read_to_string(repo_root().join("src/core/app/event.rs"))
        .expect("core event source should load");
    assert!(
        event_source.contains("SnapshotChanged(Arc<AppSnapshot>)"),
        "SnapshotChanged and CoreDispatchOutcome must share the same snapshot allocation"
    );
}

#[test]
fn parallel_presentation_is_owned_by_a_single_control_plane_sample() {
    let host_source = fs::read_to_string(
        repo_root()
            .join("crates/services/src/application/service/parallel_mode/control_plane/host.rs"),
    )
    .expect("parallel control-plane host source should load");
    for required in [
        "pub struct ParallelModeControlPlanePresentationProjection",
        "pub fn presentation_projection(&self)",
        "let service = self.service();",
        "supervisor_inspection_state: service.supervisor_inspection_state().clone()",
        "last_dispatch_withheld_reason: service",
    ] {
        assert!(
            host_source.contains(required),
            "one host mutex acquisition must capture every parallel presentation fact: {required}"
        );
    }
}

#[test]
fn approval_review_persistence_enters_through_core_runtime() {
    let controller_source = fs::read_to_string(repo_root().join("src/core/app/controller.rs"))
        .expect("core controller source should be readable");
    assert!(
        controller_source.contains("CoreEffect::PersistApprovalReview { correlation }"),
        "approval review persistence must positively enter through the typed Core effect"
    );
}

#[test]
fn kernel_protocol_only_maps_wire_types_to_core() {
    // plan 18 K3-1, #3931: the protocol translates JSON-RPC types to core commands and events. It is below the
    // inbound adapters and composition, and both use it, so it must not reach either of them.
    assert_no_forbidden_references_in_paths(
        "kernel protocol must stay a pure wire/core mapping",
        &["src/kernel_protocol"],
        &[
            "crate::application::service",
            "crate::application::port::outbound::review_center_repository_port",
            "crate::composition",
            "crate::kernel::",
            "crate::adapter",
            "crate::core::app::CoreController",
            "crate::core::app::AppState",
            "crate::core::app::TurnStreamState",
            "crate::core::app::turn_stream::TurnStreamState",
            "crate::core::runtime",
            "std::thread",
            "tokio",
        ],
    );
}

#[test]
fn composition_reaches_inbound_adapters_only_to_assemble_the_gateway() {
    // #3931: composition runs the kernel, so a kernel module that needs an inbound type makes a cycle. Only the
    // files that build the Gateway process can name it. Do not add a file: move the shared type down instead.
    const GATEWAY_ASSEMBLY: &[&str] = &[
        "src/composition/production.rs",
        "src/composition/production/gateway_startup.rs",
    ];
    let repo_root = repo_root();
    let mut violations = Vec::new();
    for path in rust_files_under(&repo_root.join("src/composition")) {
        let relative_path = relative_path(&repo_root, &path);
        if is_test_only_path(&path) || GATEWAY_ASSEMBLY.contains(&relative_path.as_str()) {
            continue;
        }
        collect_forbidden_references(
            &fs::read_to_string(&path).expect("composition source should load"),
            &relative_path,
            "composition must not depend on inbound adapters outside the Gateway assembly",
            &["crate::adapter::inbound"],
            &mut violations,
        );
    }
    assert!(violations.is_empty(), "{}", format_violations(&violations));
}

fn kernel_and_composition_files() -> Vec<PathBuf> {
    ["src/kernel", "src/composition"]
        .iter()
        .flat_map(|root| rust_files_under(&repo_root().join(root)))
        .collect()
}

#[test]
fn kernel_execution_knows_neither_its_assembly_nor_an_adapter() {
    // #3933: composition builds the kernel and joins it to adapters. A kernel module that names either of them
    // brings back the cycle, so it takes a port or a function from composition instead.
    let repo_root = repo_root();
    let mut violations = Vec::new();
    for path in rust_files_under(&repo_root.join("src/kernel")) {
        let relative_path = relative_path(&repo_root, &path);
        // The simulation is a test module that runs the kernel with real local stores.
        if is_test_only_path(&path)
            || relative_path.starts_with("src/kernel/kernel_host/simulation")
        {
            continue;
        }
        collect_forbidden_references(
            &fs::read_to_string(&path).expect("kernel source should load"),
            &relative_path,
            "the kernel must not depend on composition or an adapter",
            &["crate::composition", "crate::adapter", "tokio"],
            &mut violations,
        );
    }
    assert!(violations.is_empty(), "{}", format_violations(&violations));
}

#[test]
fn inbound_adapters_use_only_the_kernel_client_interface() {
    // #3933: `src/kernel/mod.rs` reexports the names a client needs. Its modules are for composition, which builds
    // the kernel, so an inbound adapter that names one of them reaches around the kernel host.
    let kernel = fs::read_to_string("src/kernel/mod.rs").expect("kernel module should load");
    let modules = kernel
        .lines()
        .filter_map(|line| line.strip_prefix("pub(crate) mod ")?.strip_suffix(';'))
        // The rule table takes static patterns. A test process can keep these few strings.
        .map(|module| &*format!("crate::kernel::{module}").leak())
        .collect::<Vec<&'static str>>();
    assert!(modules.len() > 5, "the kernel modules must be found");
    assert_no_forbidden_references_in_paths(
        "inbound adapters must use only the names that crate::kernel reexports",
        CLIENT_INGRESS_PATHS,
        &modules,
    );
}

#[test]
fn kernel_host_owns_the_kernel_thread_without_transport_types() {
    // plan 18 K3-2: the kernel host meets async transports only through channels, so core,
    // application, and the host itself stay free of tokio and inbound adapter types.
    assert_no_forbidden_references_in_paths(
        "kernel host must not depend on transports or inbound adapters",
        &["src/kernel/kernel_host.rs"],
        &["tokio", "crate::adapter::inbound", "async fn"],
    );
}

#[test]
fn repository_kernel_assembly_stays_free_of_transports() {
    // plan 18 K3-4: the repository kernel takes the lock and starts the host. The Gateway reaches it
    // through channels only, so the assembly also stays free of tokio and inbound adapters.
    assert_no_forbidden_references_in_paths(
        "repository kernel assembly must not depend on transports or inbound adapters",
        &["src/composition/repository_kernel.rs"],
        &["tokio", "crate::adapter::inbound", "async fn"],
    );
}

#[test]
fn gateway_kernel_takes_the_repository_lock_and_recovers_before_building_the_runtime() {
    let compact_production_source = |source: &str| {
        production_lines(source)
            .into_iter()
            .map(|line| line.text)
            .collect::<String>()
            .chars()
            .filter(|character| !character.is_whitespace())
            .collect::<String>()
            .replace(",)", ")")
    };
    let kernel = fs::read_to_string("src/composition/repository_kernel.rs")
        .expect("repository kernel source should load");
    let kernel = compact_production_source(&kernel);
    let lock = kernel
        .find("RepositoryKernelLockAdapter::acquire_for_owner(")
        .expect("the repository kernel must take the lock");
    // The invariant is the admission argument and its ordering. Later dependencies can follow it.
    let build = kernel
        .match_indices(
            "production::build_headless_kernel_runtime(workspace_dir,app_server,runtime_issues,admission",
        )
        .find_map(|(start, prefix)| {
            kernel[start + prefix.len()..]
                .starts_with([',', ')'])
                .then_some(start)
        })
        .expect("the repository kernel must build its runtime with the shared issue admission");
    let recovery = kernel
        .find("recover_issue_binding_pause(&issues)?")
        .expect("the shared issue pause must be recovered before runtime construction");
    let runtime_factory = kernel
        .find("letmutruntime=build_runtime()?;")
        .expect("the recovered runtime factory must be invoked after pause recovery");
    assert!(
        lock < build,
        "the repository kernel must take the lock before it builds the runtime"
    );
    assert!(
        recovery < runtime_factory,
        "the shared issue pause must be recovered before the runtime factory is invoked"
    );
}

#[test]
fn inbound_adapters_do_not_block_switching_conversations_while_a_turn_runs() {
    // plan 18 K2-4: opening a conversation only changes the shown thread; Core finishes the left
    // one in the background, so no inbound adapter may refuse the switch.
    assert_no_forbidden_references_in_paths(
        "inbound adapters must not refuse conversation switches while work runs",
        CLIENT_INGRESS_PATHS,
        &[
            "wait for completion before switching sessions",
            "wait for completion before starting a new draft",
            "wait before switching sessions",
        ],
    );
}

#[test]
fn inbound_adapters_do_not_drive_the_runtime_host_or_its_internal_decisions() {
    // plan 18 K1-6: the runtime host owns the clock, the post-turn trigger, routing, and the
    // auto-follow submission. Inbound adapters only send user commands and view state.
    assert_no_forbidden_references_in_paths(
        "inbound adapters must not construct host-only Core inputs",
        CLIENT_INGRESS_PATHS,
        &[
            "CoreInput::Tick",
            "ResolvePostTurnContinuation",
            "EvaluateCompletedTurn",
            "AppCommand::EvaluatePostTurn",
            "SetParallelModeEnabled",
            "bind_parallel_mode_source",
            "observe_parallel_mode",
            "ResubmitQueuedThreadPrompt",
            "RestoreQueuedThreadPrompts",
        ],
    );
    assert_no_production_callable_reference_named_in_paths(
        "inbound production code must not submit the auto-follow turn; the host does",
        CLIENT_INGRESS_PATHS,
        "SubmitAutoFollowTurn",
    );
    assert!(
        !production_callable_reference_lines(
            "fn sample() { send(AppCommand::SubmitAutoFollowTurn(Box::new(submission))); }",
            "SubmitAutoFollowTurn",
        )
        .is_empty(),
        "the guard must detect a tuple-variant command constructor"
    );
    let native_runtime = fs::read_to_string("src/kernel/native_client_runtime.rs").unwrap();
    // #3797: the host binds the owner once. It must not send a cached mode as a
    // second command before waiting, including a direct reference to the variant constructor.
    assert_eq!(
        production_callable_reference_lines(&native_runtime, "bind_parallel_mode_source").len(),
        1,
        "the runtime host must bind exactly one source for parallel mode"
    );
    assert!(
        production_callable_reference_lines(&native_runtime, "SetParallelModeEnabled").is_empty(),
        "the legacy host command must not replace a fresh read after a wake"
    );
    for host_input in [
        "CoreInput::Tick",
        "NativeClientEvent::ParallelTick",
        "AppCommand::EvaluateCompletedTurn",
        "AppCommand::ResolvePostTurnContinuation",
        "AppCommand::SubmitAutoFollowTurn",
        "AppCommand::ResubmitQueuedThreadPrompt",
        "AppCommand::RestoreQueuedThreadPrompts",
        "fn run_host_cycle_with_clock(",
    ] {
        assert!(
            native_runtime.contains(host_input),
            "the runtime host must own {host_input}"
        );
    }
}

#[test]
fn github_review_polling_enters_through_core_runtime() {
    assert_no_forbidden_references_in_paths(
        "inbound adapters must not start GitHub review polling setup",
        CLIENT_INGRESS_PATHS,
        &[
            "SetupGithubReviewPolling",
            "maybe_start_github_review_polling_setup",
        ],
    );
    let native_runtime = fs::read_to_string("src/kernel/native_client_runtime.rs")
        .expect("native client runtime source should load");
    assert!(
        native_runtime.contains("fn start_github_review_polling_setup_when_due")
            && native_runtime.contains("AppCommand::SetupGithubReviewPolling("),
        "the runtime host must own the GitHub review setup start"
    );
}

#[test]
fn rust_semantic_guard_ignores_comments_strings_and_test_only_items() {
    let harmless = r#"
        fn production() {
            let _ = "GithubReviewPollerService std::thread::spawn";
            // std::process::Command::new("git");
        }

        #[cfg(test)]
        fn test_only() {
            std::process::Command::new("git");
            std::thread::spawn(|| {});
        }
    "#;
    let harmless_references = rust_semantic_references(harmless);
    assert!(
        harmless_references
            .paths
            .iter()
            .all(|path| !path.starts_with("std::process") && !path.starts_with("std::thread"))
    );

    let real = r#"fn production() { std::process::Command::new("git"); }"#;
    assert!(
        rust_semantic_references(real)
            .paths
            .iter()
            .any(|path| path.starts_with("std::process::Command"))
    );
}

#[test]
fn inbound_adapters_only_wire_outbound_adapters_in_explicit_composition_roots() {
    // Static guard: R9 moved production wiring to crate::composition, so inbound adapter imports of outbound
    // implementations are now direct boundary regressions. Behavior smoke lives in production_composition tests.
    assert_no_forbidden_references(inbound_outbound_boundary_rule());
}

#[test]
fn inbound_adapters_do_not_mutate_parallel_durable_state_directly() {
    // Static guard: these method names are the durable mutation boundary. Flow tests exercise dispatch/recovery
    // behavior, while this check prevents inbound surfaces from reaching around the application service.
    for root in CLIENT_INGRESS_PATHS {
        assert_no_forbidden_references(BoundaryRule {
            name: "inbound adapters must not directly mutate parallel durable/runtime state",
            root,
            fix: "call the parallel mode application service method that owns the change instead of the durable mutation method",
            forbidden_patterns: &[
                "abandon_next_official_refresh_order",
                "acquire_official_refresh_claim",
                "apply_parallel_pool_reset_report",
                "claim_next_dispatch_command",
                "cancel_runtime_dispatch_commands",
                "clear_parallel_runtime_projections",
                "clear_parallel_runtime_projections_for_tasks",
                "enqueue_runtime_dispatch_command",
                "mark_workspace_slot_running",
                "release_distributor_queue_claim",
                "release_official_refresh_claim",
                "release_workspace_slot_lease_after_failed_start",
                "reserve_next_official_refresh_order",
                "try_acquire_distributor_queue_claim",
                "try_claim_next_runtime_dispatch_command",
                "update_runtime_dispatch_command",
                "upsert_runtime_distributor_queue_record",
                "upsert_runtime_session_detail",
                "upsert_runtime_slot_lease",
                "replace_runtime_slot_lease_if_matches",
                "upsert_runtime_task_dispatch_block",
                "transition_slot_lease",
                "write_slot_lease",
                "remove_slot_lease",
                "cleanup_slot(",
                "reset_slot_worktree_to_akra",
                "build_dispatch_plan(",
            ],
        });
    }
}

#[test]
fn semantic_path_guard_tracks_direct_grouped_and_aliased_imports() {
    // Alias resolution must also see through grouped and renamed paths.
    let semantic_forbidden_prefixes = [
        "crate::adapter::outbound",
        "crate::application::port",
        "std::process",
        "std::thread",
        "std::fs",
    ];
    let semantic_forbidden_segments = [
        "Sqlite",
        "Filesystem",
        "GitAdapter",
        "Github",
        "PlanningWorkspaceUseCases",
    ];
    for source in [
        "fn sample() { std::thread::spawn(|| {}); }",
        "use std::{fs, process, thread}; fn sample() { thread::spawn(|| {}); }",
        "use std::thread as worker; fn sample() { worker::spawn(|| {}); }",
        "use std as system; fn sample() { system::process::Command::new(\"git\"); }",
        "use crate::adapter as adapters; fn sample() { adapters::outbound::filesystem::FilesystemPlanningWorkspaceAdapter::new(); }",
        "use crate::adapter::outbound::filesystem::FilesystemPlanningWorkspaceAdapter as Workspace; fn sample() { Workspace::new(); }",
    ] {
        assert!(
            rust_semantic_references(source).paths.iter().any(|path| {
                semantic_path_is_forbidden(
                    path,
                    &semantic_forbidden_prefixes,
                    &semantic_forbidden_segments,
                )
            }),
            "semantic post-turn guard must detect direct, grouped, and aliased imports: {source}"
        );
    }
}

#[test]
fn post_turn_execution_uses_core_owned_planning_history() {
    // The host, not the inbound adapters, starts post-turn evaluation from Core-owned inputs.

    assert_no_forbidden_references_in_paths(
        "inbound adapters must not request post-turn evaluation; the host starts it from Core state",
        CLIENT_INGRESS_PATHS,
        &[
            "AppCommand::EvaluatePostTurn",
            "AppCommand::EvaluateCompletedTurn",
            "fn execute_post_turn_evaluation",
            "fn application_post_turn_request",
        ],
    );
    let core_controller_source = fs::read_to_string("src/core/app/controller.rs").unwrap();
    let post_turn_request_from_pending =
        top_level_impl_method_source(&core_controller_source, "post_turn_request_from_pending");
    let compact_post_turn_request = post_turn_request_from_pending
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect::<String>();
    assert!(
        compact_post_turn_request.contains("planning_worker_panel_state:Default::default()"),
        "the Core-built request must carry only a neutral panel placeholder until admission binds its history seed"
    );
    let native_runtime_source = fs::read_to_string("src/kernel/native_client_runtime.rs").unwrap();
    assert!(
        native_runtime_source.contains("AppCommand::EvaluateCompletedTurn"),
        "the host must start post-turn evaluation after Core reports a due completed turn"
    );

    assert_no_production_callable_reference_named_in_paths(
        "production inbound adapters must not call or retain the old post-turn panel-state helper",
        CLIENT_INGRESS_PATHS,
        "post_turn_worker_panel_start_state",
    );
    for source in [
        "fn sample(service: &PlanningRuntimeUseCases) { service.post_turn_worker_panel_start_state(); }",
        "fn sample(service: &PlanningRuntimeUseCases) { PlanningRuntimeUseCases::post_turn_worker_panel_start_state(service); }",
        "fn sample() { let callable = PlanningRuntimeUseCases::post_turn_worker_panel_start_state; use_it(callable); }",
        "fn sample() { invoke!(PlanningRuntimeUseCases::post_turn_worker_panel_start_state); }",
    ] {
        assert!(
            !production_callable_reference_lines(source, "post_turn_worker_panel_start_state")
                .is_empty(),
            "old helper guard must detect direct, UFCS, function-pointer, path, and macro references: {source}"
        );
    }

    let core_controller = fs::read_to_string("src/core/app/controller.rs").unwrap();
    let conversation_turn_reducer =
        fs::read_to_string("src/core/app/conversation_turn_reducer.rs").unwrap();
    let planning_reducer = fs::read_to_string("src/core/app/planning_reducer.rs").unwrap();
    let core_event = fs::read_to_string("src/core/app/event.rs").unwrap();
    let core_runtime = fs::read_to_string("src/core/runtime/driver.rs").unwrap();

    let planning_syntax =
        syn::parse_file(&planning_reducer).expect("planning reducer source should parse");
    let planning_fields = named_struct_fields(&planning_syntax, "PlanningFeatureReducer");
    let history_seed = planning_fields
        .iter()
        .find(|field| {
            field
                .ident
                .as_ref()
                .is_some_and(|ident| ident == "worker_panel_history_seed")
        })
        .expect("PlanningFeatureReducer must own the planning-worker panel history seed");
    assert!(
        is_named_path_type(&history_seed.ty, "PlanningWorkerPanelState"),
        "Core planning-worker history seed must retain the complete domain panel state"
    );

    let start_state =
        top_level_impl_method_source(&planning_reducer, "begin_post_turn_worker_panel");
    let compact_start_state = start_state
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect::<String>();
    assert!(
        compact_start_state.contains("request:&PostTurnRequest")
            && compact_start_state.contains("letmutstate=self.worker_panel_history_seed.clone()")
            && !compact_start_state.contains("request.planning_worker_panel_state"),
        "planning reducer start-state policy must derive history from its own seed, never the inbound request field"
    );

    // plan 18 K2-3: both admission paths (host-started due evaluation and the explicit command)
    // share one started-outcome builder.
    let handle_input_inner = top_level_impl_method_source(&core_controller, "handle_input_inner");
    let compact_handle_input = handle_input_inner
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect::<String>();
    let started_outcome =
        top_level_impl_method_source(&core_controller, "post_turn_evaluation_started_outcome");
    let compact_started_outcome = started_outcome
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect::<String>();
    assert!(
        compact_handle_input
            .matches("self.post_turn_evaluation_started_outcome(correlation,")
            .count()
            == 2
            && compact_started_outcome
                .contains("self.planning.begin_post_turn_worker_panel(request.as_ref())")
            && compact_started_outcome.contains(
                "request.planning_worker_panel_state=planning_worker_panel_state.clone()"
            ),
        "Core admission must overwrite the effect request with the state derived from Core history"
    );
    let accepted_reducer_settlement = compact_handle_input
        .find("conversation_turn.complete_post_turn_evaluation(&correlation,execution.as_ref())")
        .expect("Core must delegate exact post-turn settlement to the feature reducer");
    let history_seed_commit = compact_handle_input
        .find("self.planning.accept_post_turn_worker_panel(execution.as_ref())")
        .expect("Core must retain the accepted completion as the next history seed");
    assert!(
        accepted_reducer_settlement < history_seed_commit,
        "Core history may change only after the feature reducer accepts exact settlement"
    );
    // plan 18 K2-3, Q5-2: the reducer finds the owning session; the method of that session gates.
    let post_turn_settlement =
        top_level_impl_method_source(&conversation_turn_reducer, "accept_post_turn_evaluation");
    let compact_post_turn_settlement = post_turn_settlement
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect::<String>();
    let exact_correlation_guard = compact_post_turn_settlement
        .find("active_post_turn_evaluation_correlation()!=Some(correlation)")
        .expect("feature reducer must reject a completion outside the exact active lease");
    let exact_execution_guard = compact_post_turn_settlement
        .find("!correlation.matches_execution(execution)")
        .expect("feature reducer must reject a mismatched execution identity");
    let accepted_turn_guard = compact_post_turn_settlement
        .find("accept_post_turn_evaluation_completion(execution)")
        .expect("feature reducer must let turn authority accept exact completion");
    assert!(
        exact_correlation_guard < accepted_turn_guard
            && exact_execution_guard < accepted_turn_guard,
        "turn acceptance must follow exact correlation and execution identity gates"
    );

    let reset_history_seed =
        top_level_impl_method_source(&planning_reducer, "reset_worker_panel_history");
    let compact_reset_history_seed = reset_history_seed
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect::<String>();
    assert!(
        compact_reset_history_seed
            .contains("self.worker_panel_history_seed=PlanningWorkerPanelState::default()"),
        "conversation lifecycle reset must discard the prior planning-worker panel history"
    );
    let reset_call_lines =
        production_callable_reference_lines(&core_controller, "reset_worker_panel_history");
    assert_eq!(
        reset_call_lines.len(),
        2,
        "Core must reset planning-worker history exactly once for invalidation and once for common conversation-load admission; calls: {reset_call_lines:?}"
    );

    for required in [
        "fn post_turn_start_state_obeys_priority_and_preserves_panel_detail()",
        "fn post_turn_panel_history_updates_only_after_exact_accepted_completion()",
        "fn conversation_lifecycle_resets_post_turn_panel_history()",
    ] {
        assert!(
            core_controller.contains(required),
            "Core post-turn panel-state ownership is missing: {required}"
        );
    }
    assert!(
        core_event.contains("PostTurnEvaluationStarted(PlanningWorkerPanelState)"),
        "Core must publish the full post-turn panel state before dispatching evaluation"
    );
    assert!(
        core_runtime.contains("fn immediate_post_turn_completion_keeps_started_event_first()"),
        "Core runtime must prove Started precedes an immediate completion"
    );
}

#[test]
fn post_turn_evaluation_uses_one_core_owned_exact_correlation() {
    let request =
        fs::read_to_string("src/core/app/request.rs").expect("Core request source should load");
    for required in [
        "pub struct PostTurnEvaluationCorrelation",
        "pub generation: u64",
        "pub thread_id: String",
        "pub completed_turn_id: String",
        "pub turn_workspace_directory: String",
        "pub planning_workspace_directory: String",
        "pub fn matches_execution",
        "execution.evaluation.provenance.completed_turn_id",
        "queue_mutation_receipt",
    ] {
        assert!(
            request.contains(required),
            "post-turn exact correlation contract is missing: {required}"
        );
    }

    let effect =
        fs::read_to_string("src/core/app/effect.rs").expect("Core effect source should load");
    let event = fs::read_to_string("src/core/app/event.rs").expect("Core event source should load");
    assert!(
        effect.contains("EvaluatePostTurn {")
            && effect.contains("correlation: PostTurnEvaluationCorrelation")
            && effect.contains("request: Box<PostTurnRequest>"),
        "post-turn effect must carry the Core-owned correlation beside the domain request"
    );
    assert!(
        event.contains("PostTurnEvaluationCompleted {")
            && event.contains("correlation: PostTurnEvaluationCorrelation")
            && event.contains("execution: Box<PostTurnExecution>"),
        "post-turn completion must return the same Core-owned correlation"
    );

    let controller = fs::read_to_string("src/core/app/controller.rs")
        .expect("Core controller source should load");
    let reducer = fs::read_to_string("src/core/app/conversation_turn_reducer.rs")
        .expect("conversation/turn reducer source should load");
    let post_turn_state = fs::read_to_string("src/core/app/post_turn_state.rs")
        .expect("post-turn state source should load");
    let runtime_authority = fs::read_to_string("src/core/app/conversation_runtime.rs")
        .expect("conversation runtime authority source should load");
    let production_controller = production_source_before_inline_tests(&controller);
    let production_reducer = production_source_before_inline_tests(&reducer);
    let production_post_turn_state = production_source_before_inline_tests(&post_turn_state);
    // plan 19 Q2-1: the active lease is one state of the single post-turn state owned by the runtime authority.
    assert!(
        production_post_turn_state.contains("struct ActivePostTurnEvaluation")
            && production_post_turn_state.contains("correlation: PostTurnEvaluationCorrelation")
            && production_post_turn_state
                .contains("continuation_permit: PostTurnContinuationPermit")
            && production_post_turn_state.contains("active: ActivePostTurnEvaluation")
            && production_source_before_inline_tests(&runtime_authority)
                .contains("post_turn: PostTurnState")
            && !production_reducer.contains("in_flight_post_turn_evaluation")
            && !production_reducer.contains("pending_post_turn_evaluation:")
            && production_reducer.contains("next_post_turn_evaluation_generation: u64")
            && production_reducer
                .contains("if self.active_post_turn_evaluation_correlation() != Some(correlation)")
            && production_reducer.contains("|| !correlation.matches_execution(execution)")
            && production_reducer.contains("fn prune_post_turn_evaluation_for_lifecycle")
            && production_reducer.contains("fn cancel_active_post_turn_evaluation")
            && production_reducer.contains("active.continuation_permit.invalidate_if_current()")
            && !production_reducer
                .contains("in_flight_post_turn_evaluation: Option<(String, String)>")
            && production_controller.contains("conversation_turn: ConversationTurnFeatureReducer")
            && !production_controller.contains("in_flight_post_turn_evaluation:"),
        "ConversationTurnFeatureReducer must bind exact post-turn correlation and worker authority in one lifecycle-pruned active lease"
    );
    for behavior_test in [
        // plan 18 K2-3: completions reach their own (possibly background) session.
        "fn post_turn_completions_reach_their_own_sessions_once_across_aba()",
        "fn left_conversation_keeps_its_post_turn_lease_across_aba()",
        "fn deferred_conversation_load_keeps_the_left_evaluation_in_the_background()",
        "fn forged_post_turn_payload_cannot_settle_the_exact_lease()",
        "fn post_turn_evaluation_generation_exhaustion_fails_before_admission()",
    ] {
        assert!(
            controller.contains(behavior_test),
            "Core post-turn correlation behavior proof is missing: {behavior_test}"
        );
    }

    let runner = fs::read_to_string("src/kernel/core_effect_runner.rs")
        .expect("Core effect runner source should load");
    let production_runner = production_source_before_inline_tests(&runner);
    assert!(
        production_runner.contains("correlation: correlation.clone()")
            && production_runner.contains(
                "post_turn_evaluation_completion(correlation, &fallback_request, execution)"
            )
            && production_runner
                .contains("\"post-turn evaluation worker returned a mismatched target\"",)
            && production_runner.contains("request.continuation_permit.invalidate_if_current()"),
        "normal, malformed, and panic post-turn worker outcomes must preserve exact correlation and settle safely"
    );
    assert!(
        runner.contains(
            "fn mismatched_post_turn_execution_becomes_one_correlated_safe_failure_with_local_revoke()",
        ),
        "composition must prove malformed post-turn output becomes one correlated safe failure without invalidating a newer permit"
    );

    let planning_contracts =
        fs::read_to_string("crates/domain/src/domain/planning/runtime_contracts.rs")
            .expect("planning runtime contracts should load");
    assert!(
        planning_contracts.contains("request_valid: std::sync::Arc<std::sync::atomic::AtomicBool>")
            && planning_contracts.contains("&& self.request_valid.load(Ordering::SeqCst)")
            && planning_contracts
                .contains("std::sync::Arc::ptr_eq(&self.request_valid, &other.request_valid)")
            && planning_contracts.contains("newer_request.is_current()"),
        "worker failure must invalidate only its request-local permit, not a newer request in the shared gate generation"
    );
}

#[test]
fn outbound_adapters_do_not_depend_on_inbound_adapters() {
    // Static guard: outbound adapters implement ports and should never depend on inbound transport/UI code.
    assert_no_forbidden_references(BoundaryRule {
        name: "outbound adapters must not depend on inbound adapters or core runtime",
        root: "crates/outbound/src/adapter/outbound",
        fix: "move the shared type into src/application or crates/domain; outbound adapters depend only on ports and domain types",
        forbidden_patterns: &["crate::adapter::inbound::", "crate::core::"],
    });
}

// A transferred Port is still a real contract. Follow only these exact public
// compatibility paths, and inspect the destination declaration instead of
// exempting a shim because its filename is known.
struct TransferredOutboundPort {
    shim: &'static str,
    crate_root: &'static str,
    module_path: &'static [&'static str],
    trait_name: &'static str,
}

const TRANSFERRED_OUTBOUND_PORTS: &[TransferredOutboundPort] = &[
    TransferredOutboundPort {
        shim: "crates/ports/src/application/port/outbound/issue_policy_source_port.rs",
        crate_root: "crates/issue-core/src/lib.rs",
        module_path: &["akra_issue_core", "issue_policy_source_port"],
        trait_name: "IssuePolicySourcePort",
    },
    TransferredOutboundPort {
        shim: "crates/ports/src/application/port/outbound/issue_template_source_port.rs",
        crate_root: "crates/issue-core/src/lib.rs",
        module_path: &["akra_issue_core", "issue_template_source_port"],
        trait_name: "IssueTemplateSourcePort",
    },
    TransferredOutboundPort {
        shim: "crates/ports/src/application/port/outbound/task_evidence_artifact_port.rs",
        crate_root: "crates/verification/src/lib.rs",
        module_path: &["akra_verification", "ports", "task_evidence_artifact_port"],
        trait_name: "TaskEvidenceArtifactPort",
    },
    TransferredOutboundPort {
        shim: "crates/ports/src/application/port/outbound/task_verification_runner_port.rs",
        crate_root: "crates/verification/src/lib.rs",
        module_path: &[
            "akra_verification",
            "ports",
            "task_verification_runner_port",
        ],
        trait_name: "TaskVerificationRunnerPort",
    },
];

fn outbound_port_has_unconditional_attributes(attributes: &[syn::Attribute]) -> bool {
    // These four compatibility APIs are unconditional. Conditional or redirected
    // declarations require explicit analyzer support instead of a guessed path.
    !attributes.iter().any(|attribute| {
        ["cfg", "cfg_attr", "path"]
            .iter()
            .any(|name| attribute.path().is_ident(name))
    })
}

fn outbound_port_defines_public_trait(syntax: &syn::File, expected: &str) -> bool {
    outbound_port_has_unconditional_attributes(&syntax.attrs)
        && syntax.items.iter().any(|item| {
            matches!(item, syn::Item::Trait(item)
                if item.ident == expected
                    && matches!(item.vis, syn::Visibility::Public(_))
                    && outbound_port_has_unconditional_attributes(&item.attrs))
        })
}

fn outbound_port_use_exports(tree: &syn::UseTree, module_path: &[&str], trait_name: &str) -> bool {
    match tree {
        syn::UseTree::Group(group) => {
            group.items.len() == 1
                && group
                    .items
                    .first()
                    .is_some_and(|item| outbound_port_use_exports(item, module_path, trait_name))
        }
        syn::UseTree::Path(path) => module_path.split_first().is_some_and(|(head, tail)| {
            path.ident == *head && outbound_port_use_exports(&path.tree, tail, trait_name)
        }),
        syn::UseTree::Glob(_) => module_path.is_empty(),
        syn::UseTree::Name(name) => module_path.is_empty() && name.ident == trait_name,
        syn::UseTree::Rename(_) => false,
    }
}

fn outbound_port_parse(source: &str, path: &str) -> Result<syn::File, String> {
    syn::parse_file(source).map_err(|error| format!("{path}: invalid Rust: {error}"))
}

fn outbound_port_contract(
    relative_path: &str,
    source: &str,
    read: &impl Fn(&str) -> Result<Option<String>, String>,
) -> Result<(), String> {
    let Some(contract) = TRANSFERRED_OUTBOUND_PORTS
        .iter()
        .find(|contract| contract.shim == relative_path)
    else {
        // Keep the established inline-module policy outside this narrow change.
        return if source.contains("trait ") && source.contains("Port") {
            Ok(())
        } else {
            Err("outbound port module must define a Port trait contract".to_string())
        };
    };

    let shim = outbound_port_parse(source, relative_path)?;
    // This also supports the common base before a later Port is extracted.
    if outbound_port_defines_public_trait(&shim, contract.trait_name) {
        return Ok(());
    }
    let [syn::Item::Use(export)] = shim.items.as_slice() else {
        return Err("transferred Port must be an exact public reexport shim".to_string());
    };
    if !matches!(export.vis, syn::Visibility::Public(_))
        || !outbound_port_has_unconditional_attributes(&shim.attrs)
        || !outbound_port_has_unconditional_attributes(&export.attrs)
        || !outbound_port_use_exports(&export.tree, contract.module_path, contract.trait_name)
    {
        return Err(format!(
            "transferred Port must publicly reexport {}::{}",
            contract.module_path.join("::"),
            contract.trait_name
        ));
    }

    let mut current_path = contract.crate_root.to_string();
    let mut current_source = read(&current_path)?
        .ok_or_else(|| format!("transferred Port crate root is missing: {current_path}"))?;
    let mut directory = contract
        .crate_root
        .rsplit_once('/')
        .expect("registered crate roots have a parent directory")
        .0
        .to_string();

    for module_name in &contract.module_path[1..] {
        let syntax = outbound_port_parse(&current_source, &current_path)?;
        let declarations = syntax
            .items
            .iter()
            .filter_map(|item| match item {
                syn::Item::Mod(module) if module.ident == *module_name => Some(module),
                _ => None,
            })
            .collect::<Vec<_>>();
        let [module] = declarations.as_slice() else {
            return Err(format!(
                "{current_path}: expected one public module {module_name}"
            ));
        };
        if !matches!(module.vis, syn::Visibility::Public(_))
            || module.content.is_some()
            || !outbound_port_has_unconditional_attributes(&syntax.attrs)
            || !outbound_port_has_unconditional_attributes(&module.attrs)
        {
            return Err(format!(
                "{current_path}: {module_name} must be an unconditional public file module"
            ));
        }

        directory = format!("{directory}/{module_name}");
        let direct_path = format!("{directory}.rs");
        let nested_path = format!("{directory}/mod.rs");
        match (read(&direct_path)?, read(&nested_path)?) {
            (Some(source), None) => {
                current_path = direct_path;
                current_source = source;
            }
            (None, Some(source)) => {
                current_path = nested_path;
                current_source = source;
            }
            (None, None) => {
                return Err(format!(
                    "transferred Port module is missing: {direct_path} or {nested_path}"
                ));
            }
            (Some(_), Some(_)) => {
                return Err(format!(
                    "transferred Port module is ambiguous: {direct_path} and {nested_path}"
                ));
            }
        }
    }

    let destination = outbound_port_parse(&current_source, &current_path)?;
    if !outbound_port_defines_public_trait(&destination, contract.trait_name) {
        return Err(format!(
            "{current_path}: must define the public trait {}",
            contract.trait_name
        ));
    }
    Ok(())
}

fn outbound_port_fixture(contract: &TransferredOutboundPort) -> HashMap<String, String> {
    let mut sources = HashMap::new();
    let mut path = contract.crate_root.to_string();
    let mut directory = path.rsplit_once('/').unwrap().0.to_string();
    for module_name in &contract.module_path[1..] {
        sources.insert(path, format!("pub mod {module_name};"));
        directory = format!("{directory}/{module_name}");
        path = format!("{directory}.rs");
    }
    sources.insert(path, format!("pub trait {} {{}}", contract.trait_name));
    sources
}

fn check_outbound_port_fixture(
    contract: &TransferredOutboundPort,
    shim: &str,
    sources: &HashMap<String, String>,
) -> Result<(), String> {
    outbound_port_contract(contract.shim, shim, &|path| Ok(sources.get(path).cloned()))
}

#[test]
fn outbound_port_reexports_resolve_real_public_traits() {
    for contract in TRANSFERRED_OUTBOUND_PORTS {
        let sources = outbound_port_fixture(contract);
        let path = contract.module_path.join("::");
        for shim in [
            format!("pub use {path}::*;"),
            format!("pub use {path}::{};", contract.trait_name),
            format!("pub use {path}::{{{}}};", contract.trait_name),
        ] {
            assert!(check_outbound_port_fixture(contract, &shim, &sources).is_ok());
        }
        // Before extraction the real public declaration still satisfies the rule.
        let inline = format!("pub trait {} {{}}", contract.trait_name);
        assert!(check_outbound_port_fixture(contract, &inline, &HashMap::new()).is_ok());
    }
}

#[test]
fn outbound_port_reexports_reject_forged_or_nonpublic_paths() {
    let contract = &TRANSFERRED_OUTBOUND_PORTS[0];
    let sources = outbound_port_fixture(contract);
    let path = contract.module_path.join("::");
    for shim in [
        format!("use {path}::*;"),
        format!("pub(crate) use {path}::*;"),
        "pub use unrelated::issue_policy_source_port::*;".to_string(),
        format!("pub use {path}::NotAPort;"),
        format!("pub use {path}::{} as OtherPort;", contract.trait_name),
        format!(
            "pub use {path}::{{{}, Other as akra_issue_core}};",
            contract.trait_name
        ),
        format!("#[cfg(test)] pub use {path}::*;"),
        format!("#![cfg(test)]\npub use {path}::*;"),
        format!("mod akra_issue_core {{}}\npub use {path}::*;"),
        format!("// pub trait {} {{}}", contract.trait_name),
        format!(
            "pub const NOTE: &str = \"pub trait {} {{}}\";",
            contract.trait_name
        ),
    ] {
        assert!(
            check_outbound_port_fixture(contract, &shim, &sources).is_err(),
            "accepted invalid shim: {shim}"
        );
    }
}

#[test]
fn outbound_port_reexports_reject_missing_or_private_module_chains() {
    let contract = &TRANSFERRED_OUTBOUND_PORTS[0];
    let shim = format!("pub use {}::*;", contract.module_path.join("::"));
    let module_name = contract.module_path[1];
    for declaration in [
        String::new(),
        format!("mod {module_name};"),
        format!("#[cfg(test)] pub mod {module_name};"),
        format!("#![cfg(test)]\npub mod {module_name};"),
        format!("#[path = \"elsewhere.rs\"] pub mod {module_name};"),
        format!("pub mod {module_name} {{}}"),
    ] {
        let mut sources = outbound_port_fixture(contract);
        sources.insert(contract.crate_root.to_string(), declaration);
        assert!(check_outbound_port_fixture(contract, &shim, &sources).is_err());
    }
    let directory = contract.crate_root.rsplit_once('/').unwrap().0;
    let direct = format!("{directory}/{module_name}.rs");
    let nested = format!("{directory}/{module_name}/mod.rs");
    let mut sources = outbound_port_fixture(contract);
    let destination = sources.get(&direct).unwrap().clone();
    sources.insert(nested.clone(), destination);
    assert!(check_outbound_port_fixture(contract, &shim, &sources).is_err());
    sources.remove(&direct);
    assert!(check_outbound_port_fixture(contract, &shim, &sources).is_ok());
    sources.remove(&nested);
    assert!(check_outbound_port_fixture(contract, &shim, &sources).is_err());
}

#[test]
fn outbound_port_reexports_reject_missing_or_fake_destination_traits() {
    let contract = &TRANSFERRED_OUTBOUND_PORTS[0];
    let shim = format!("pub use {}::*;", contract.module_path.join("::"));
    let directory = contract.crate_root.rsplit_once('/').unwrap().0;
    let destination = format!("{directory}/{}.rs", contract.module_path[1]);
    for source in [
        String::new(),
        format!("pub struct {};", contract.trait_name),
        format!("trait {} {{}}", contract.trait_name),
        format!("#[cfg(test)] pub trait {} {{}}", contract.trait_name),
        format!("#![cfg(test)]\npub trait {} {{}}", contract.trait_name),
        format!("// pub trait {} {{}}", contract.trait_name),
        format!(
            "pub const NOTE: &str = \"pub trait {} {{}}\";",
            contract.trait_name
        ),
    ] {
        let mut sources = outbound_port_fixture(contract);
        sources.insert(destination.clone(), source);
        assert!(check_outbound_port_fixture(contract, &shim, &sources).is_err());
    }
}

#[test]
fn outbound_port_modules_follow_port_naming_contract() {
    // Static guard: port module naming is a directory/API contract, not a behavior.
    let repo_root = repo_root();
    let port_root = repo_root.join("crates/ports/src/application/port/outbound");
    let mut violations = Vec::new();

    for path in rust_files_under(&port_root) {
        let file_name = path
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or_default();
        if file_name == "mod.rs" || is_test_only_path(&path) {
            continue;
        }
        if !file_name.ends_with("_port.rs") {
            violations.push(format!(
                "{}: outbound port modules must use the *_port.rs suffix",
                relative_path(&repo_root, &path)
            ));
            continue;
        }

        let source = fs::read_to_string(&path).unwrap_or_else(|error| {
            panic!("failed to read {}: {error}", path.display());
        });
        let relative = relative_path(&repo_root, &path);
        let read = |relative: &str| match fs::read_to_string(repo_root.join(relative)) {
            Ok(source) => Ok(Some(source)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(format!("failed to read {relative}: {error}")),
        };
        if let Err(error) = outbound_port_contract(&relative, &source, &read) {
            violations.push(format!("{relative}: {error}"));
        }
    }

    assert!(
        violations.is_empty(),
        "outbound port naming contract violations:\n{}",
        violations.join("\n")
    );
}

#[test]
fn inbound_port_modules_follow_port_naming_contract() {
    let repo_root = repo_root();
    let port_root = repo_root.join("crates/ports/src/application/port/inbound");
    let mut violations = Vec::new();

    for path in rust_files_under(&port_root) {
        let file_name = path
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or_default();
        if file_name == "mod.rs" || is_test_only_path(&path) {
            continue;
        }
        if !file_name.ends_with("_port.rs") {
            violations.push(format!(
                "{}: inbound port modules must use the *_port.rs suffix",
                relative_path(&repo_root, &path)
            ));
            continue;
        }

        let source = fs::read_to_string(&path).unwrap_or_else(|error| {
            panic!("failed to read {}: {error}", path.display());
        });
        if !source.contains("trait ") || !source.contains("Port") {
            violations.push(format!(
                "{}: inbound port module must define a Port trait contract",
                relative_path(&repo_root, &path)
            ));
        }
    }

    assert!(
        violations.is_empty(),
        "inbound port naming/contract violations:\n{}",
        violations.join("\n")
    );
}

#[test]
fn only_composition_constructs_the_headless_runtime() {
    let runtime_source = fs::read_to_string("src/kernel/native_client_runtime.rs")
        .expect("native client runtime should load");
    let runtime_syntax =
        syn::parse_file(&runtime_source).expect("native client runtime must parse as Rust");
    for struct_name in [
        "NativeTuiApplicationComposition",
        "BoundNativeTuiApplication",
    ] {
        assert!(
            named_struct_fields(&runtime_syntax, struct_name)
                .iter()
                .all(|field| matches!(field.vis, syn::Visibility::Inherited)),
            "{struct_name} must keep its raw capabilities private"
        );
    }

    // R3 (#3551): the legacy TUI owner wrapper is test-only. Keep its
    // raw construction restricted and make the production entry independent
    // of the terminal-specific wrapper.
    for name in [
        "NativeTuiApplicationComposition",
        "BoundNativeTuiApplication",
    ] {
        let declaration = runtime_syntax
            .items
            .iter()
            .find_map(|item| {
                let syn::Item::Struct(item) = item else {
                    return None;
                };
                (item.ident == name).then_some(item)
            })
            .unwrap_or_else(|| panic!("missing legacy test-only wrapper {name}"));
        assert!(
            attributes_are_test_only(&declaration.attrs),
            "{name} must not be compiled into the headless production runtime"
        );
    }
    let tui_impl = runtime_syntax
        .items
        .iter()
        .find_map(|item| {
            let syn::Item::Impl(item) = item else {
                return None;
            };
            type_is_simple_path(item.self_ty.as_ref(), &["NativeTuiApplicationComposition"])
                .then_some(item)
        })
        .expect("legacy TUI attachment tests retain their wrapper");
    assert!(
        attributes_are_test_only(&tui_impl.attrs),
        "TUI-only attachment implementation must not compile in production"
    );
    let test_builders = tui_impl
        .items
        .iter()
        .filter_map(|item| {
            let syn::ImplItem::Fn(method) = item else {
                return None;
            };
            (method.sig.ident == "from_services").then_some(method)
        })
        .collect::<Vec<_>>();
    assert_eq!(
        test_builders.len(),
        1,
        "TUI tests retain one restricted builder"
    );
    assert!(
        matches!(
            &test_builders[0].vis,
            syn::Visibility::Restricted(visibility)
                if path_is_simple(&visibility.path, &["crate", "kernel"])
        ),
        "legacy TUI fixture construction must remain limited to the kernel tests"
    );
    let live_builders =
        inherent_impl_methods(&runtime_syntax, "NativeClientRuntime", "from_services");
    assert_eq!(
        live_builders.len(),
        1,
        "one direct headless production constructor"
    );
    // #3933: the kernel is a sibling of composition, so Rust visibility cannot name composition alone.
    let callers = kernel_and_composition_files()
        .into_iter()
        .chain(rust_files_under(&repo_root().join("src/adapter/inbound")))
        .chain(rust_files_under(&repo_root().join("src/kernel_protocol")))
        .filter(|path| !is_test_only_path(path))
        .filter(|path| {
            fs::read_to_string(path)
                .expect("root source should load")
                .contains("NativeClientRuntime::from_services(")
        })
        .map(|path| relative_path(&repo_root(), &path))
        .collect::<Vec<_>>();
    assert_eq!(callers, ["src/composition/production.rs"]);
}

#[test]
fn production_driving_adapters_depend_on_inbound_ports_not_application_services() {
    assert_no_forbidden_references_in_paths(
        "production driving adapters must enter through core/domain contracts or application inbound ports",
        CLIENT_INGRESS_PATHS,
        &["crate::application::service"],
    );

    let planning_projection_source = fs::read_to_string(
        repo_root()
            .join("crates/services/src/application/service/planning/application_projection.rs"),
    )
    .expect("planning projection implementation should load");
    assert!(
        planning_projection_source
            .contains("impl PlanningProjectionPort for PlanningRuntimeFacadeService"),
        "the planning service must implement the inbound planning projection port"
    );
    for forbidden_definition in [
        "pub struct PlanningApplicationProjection",
        "pub struct PlanningApplicationQueueTask",
        "pub struct PlanningApplicationSkippedTask",
    ] {
        assert!(
            !planning_projection_source.contains(forbidden_definition),
            "planning projection contracts must remain owned by the inbound port: {forbidden_definition}"
        );
    }
}

#[test]
fn temporary_parallel_runtime_store_has_been_made_private_to_single_writer() {
    // Static guard: public fields on the runtime store would bypass the single-writer facade by construction.
    let debts = collect_public_fields_in_struct(
        "crates/services/src/application/service/parallel_mode/control_plane/mod.rs",
        "ParallelModeControlPlaneRuntimeStore",
        "runtime store fields are still public; single-writer gate state should be private and mutated only by the runtime.",
    );

    assert!(
        debts.is_empty(),
        "temporary parallel single-writer debt remains. Runtime store should not expose mutable state shape as public fields:\n{}",
        format_temporary_debts(&debts)
    );
}

#[test]
fn parallel_control_plane_host_uses_explicit_synchronous_single_writer_gate() {
    // Static guard retained for the R6 architecture decision. The behavior counterpart is
    // `synchronous_mutex_facade_covers_ordering_backpressure_and_stale_completion`.
    let repo_root = repo_root();
    let host_path = repo_root
        .join("crates/services/src/application/service/parallel_mode/control_plane/host.rs");
    let source = fs::read_to_string(&host_path).unwrap_or_else(|error| {
        panic!("failed to read {}: {error}", host_path.display());
    });

    assert!(
        source.contains("R6 decision: this is intentionally a synchronous mutex-serialized facade"),
        "control-plane host must document the R6 mutex-facade decision"
    );
    assert!(
        source.contains("Mutex<ParallelModeControlPlaneService"),
        "control-plane host must keep one application-owned synchronous gate"
    );
    assert!(
        !source.contains("mpsc::") && !source.contains("tokio::sync::mpsc"),
        "R6 keeps the control-plane host synchronous; do not add a mailbox actor in this slice"
    );
}

#[test]
fn temporary_parallel_control_surfaces_no_longer_bypass_control_plane_gate() {
    // Static guard retained because a raw service escape hatch is visible in source before it shows up as
    // broken behavior. Control-plane command behavior is covered by the parallel_mode test suite.
    let debts = collect_pattern_debts(PARALLEL_CONTROL_PLANE_BYPASS_DEBTS);

    assert!(
        debts.is_empty(),
        "temporary parallel control-surface debt remains. Parallel control should enter through commands and gate-owned effects only:\n{}",
        format_temporary_debts(&debts)
    );
}

#[test]
fn rust_aware_crate_reference_scan_handles_groups_aliases_and_test_modules() {
    let source = r###"
use crate::{
    application::service::Runner,
    domain::Model as DomainModel,
};

const DISPLAY_ONLY: &str = "crate::adapter::outbound::NotADependency";

fn production_path() {
    let _ = crate::
        core::Runtime;
    // crate::diagnostics::CommentOnly
}

macro_rules! emit_runtime {
    () => { crate::adapter::outbound::MacroAdapter::new() };
}

wire!(crate::{adapter::outbound::GroupedAdapter, domain::GroupedModel});
invoke!(crate::composition::Builder);

struct Fixture;

impl Fixture {
    #[cfg(test)]
    fn test_only_macro() {
        invoke!(crate::adapter::outbound::TestOnlyMacro);
    }

    #[cfg_attr(test, allow(dead_code))]
    fn production_macro() {
        invoke!(crate::core::CfgAttrRuntime);
    }
}

#[cfg(test)]
mod tests {
    use crate::adapter::outbound::TestOnlyAdapter;
}
"###;

    let references = rust_crate_references(source)
        .into_iter()
        .map(|reference| reference.path)
        .collect::<Vec<_>>();

    assert_eq!(
        references,
        vec![
            "crate::application::service::Runner",
            "crate::domain::Model",
            "crate::core::Runtime",
            "crate::adapter::outbound::MacroAdapter::new",
            "crate::adapter::outbound::GroupedAdapter",
            "crate::domain::GroupedModel",
            "crate::composition::Builder",
            "crate::core::CfgAttrRuntime",
        ]
    );
}

#[test]
fn production_pattern_scan_ignores_comments_and_rust_literals() {
    let source = r####"
const NORMAL: &str = "Command::new and crate::adapter::outbound::Fake";
const RAW: &str = r#"std::process and crate::core::Fake"#;
// StartupService and crate::application::Fake
/* nested /* PlanningServices */ crossterm */

fn production() {
    let _ = crate::
        adapter::outbound::ProductionDependency;
    Command::new("akra");
}

#[cfg_attr(test, allow(dead_code))]
fn cfg_attr_item_stays_in_production_scan() {
    std::process::id();
}

struct Fixture;

impl Fixture {
    #[cfg_attr(test, allow(dead_code))]
    fn cfg_attr_associated_item_stays_in_production_scan() {
        AssociatedProductionMarker::run();
    }

    #[cfg(test)]
    fn test_only_associated_item() {
        AssociatedTestMarker::run();
    }
}

#[cfg(test)]
fn test_only() {
    std::process::Command::new("ignored");
}
"####;
    let production = production_lines(source)
        .into_iter()
        .map(|line| line.text)
        .collect::<Vec<_>>()
        .join("\n");

    assert!(production.contains("Command::new"));
    assert!(production.contains("std::process::id"));
    assert!(production.contains("AssociatedProductionMarker::run"));
    assert!(!production.contains("crate::adapter"));
    assert!(!production.contains("std::process::Command"));
    assert!(!production.contains("AssociatedTestMarker"));
    assert!(!production.contains("StartupService"));
    assert!(!production.contains("PlanningServices"));

    let line_of = |fragment| {
        source
            .lines()
            .position(|line| line.contains(fragment))
            .unwrap()
            + 1
    };
    let mut violations = Vec::new();
    collect_forbidden_references(
        source,
        "fixture.rs",
        "fixture boundary",
        &[
            "crate::adapter::outbound",
            "Command::new",
            "StartupService",
            "AssociatedTestMarker",
        ],
        &mut violations,
    );
    assert_eq!(
        violations
            .iter()
            .map(|violation| (violation.pattern, violation.line))
            .collect::<Vec<_>>(),
        [
            ("crate::adapter::outbound", line_of("let _ = crate::")),
            ("Command::new", line_of(r#"Command::new("akra")"#)),
        ],
    );
}

fn production_source_before_inline_tests(source: &str) -> String {
    let test_module_index = ["#[cfg(test)]\nmod ", "#[cfg(test)]\r\nmod "]
        .into_iter()
        .filter_map(|marker| source.find(marker))
        .min()
        .unwrap_or(source.len());
    source[..test_module_index].to_string()
}

fn assert_no_forbidden_references(rule: BoundaryRule) {
    let repo_root = repo_root();
    let root = repo_root.join(rule.root);
    // A moved layer must fail here. An empty scan would pass without a check.
    assert!(root.exists(), "missing guarded source: {}", rule.root);
    let mut violations = Vec::new();

    for path in rust_files_under(&root) {
        if is_test_only_path(&path) {
            continue;
        }

        let source = fs::read_to_string(&path).unwrap_or_else(|error| {
            panic!("failed to read {}: {error}", path.display());
        });
        let relative_path = relative_path(&repo_root, &path);

        collect_forbidden_references(
            &source,
            &relative_path,
            rule.name,
            rule.forbidden_patterns,
            &mut violations,
        );
    }

    assert!(
        violations.is_empty(),
        "architecture boundary violations:\n{}\nFix: {}",
        format_violations(&violations),
        rule.fix
    );
}

fn assert_only_allowed_crate_references(rule: AllowedCrateReferenceRule) {
    let repo_root = repo_root();
    let root = repo_root.join(rule.root);
    // A moved layer must fail here. An empty scan would pass without a check.
    assert!(root.exists(), "missing guarded source: {}", rule.root);
    let mut violations = Vec::new();

    for path in rust_files_under(&root) {
        if is_test_only_path(&path) {
            continue;
        }

        let source = fs::read_to_string(&path).unwrap_or_else(|error| {
            panic!("failed to read {}: {error}", path.display());
        });
        let relative_path = relative_path(&repo_root, &path);

        for crate_reference in rust_crate_references(&source) {
            if !rule.allowed_prefixes.iter().any(|allowed_prefix| {
                crate_reference_matches_prefix(&crate_reference.path, allowed_prefix)
            }) {
                violations.push(BoundaryViolation {
                    rule: rule.name,
                    path: relative_path.clone(),
                    line: crate_reference.line,
                    pattern: "crate::",
                    text: source_line(&source, crate_reference.line),
                });
            }
        }
    }

    assert!(
        violations.is_empty(),
        "architecture boundary violations:\n{}",
        format_violations(&violations)
    );
}

fn assert_no_forbidden_references_in_paths(
    rule_name: &'static str,
    path_suffixes: &[&str],
    forbidden_patterns: &[&'static str],
) {
    let repo_root = repo_root();
    let mut violations = Vec::new();

    for path_suffix in path_suffixes {
        let root = repo_root.join(path_suffix);
        for path in rust_files_for_path(&root) {
            if is_test_only_path(&path) {
                continue;
            }

            let source = fs::read_to_string(&path).unwrap_or_else(|error| {
                panic!("failed to read {}: {error}", path.display());
            });
            let relative_path = relative_path(&repo_root, &path);

            collect_forbidden_references(
                &source,
                &relative_path,
                rule_name,
                forbidden_patterns,
                &mut violations,
            );
        }
    }

    assert!(
        violations.is_empty(),
        "architecture boundary violations:\n{}",
        format_violations(&violations)
    );
}

fn collect_forbidden_references(
    source: &str,
    path: &str,
    rule: &'static str,
    forbidden_patterns: &[&'static str],
    violations: &mut Vec<BoundaryViolation>,
) {
    let syntax = parse_architecture_source(source);
    let (crate_patterns, literal_patterns): (Vec<_>, Vec<_>) = forbidden_patterns
        .iter()
        .copied()
        .partition(|pattern| pattern.starts_with("crate::"));

    if !crate_patterns.is_empty() {
        for reference in crate_references_in_syntax(&syntax) {
            for &pattern in &crate_patterns {
                if crate_reference_matches_prefix(&reference.path, pattern) {
                    violations.push(BoundaryViolation {
                        rule,
                        path: path.to_owned(),
                        line: reference.line,
                        pattern,
                        text: source_line(source, reference.line),
                    });
                }
            }
        }
    }

    if !literal_patterns.is_empty() {
        for line in production_lines_in_syntax(source, &syntax) {
            for &pattern in &literal_patterns {
                if line.text.contains(pattern) {
                    violations.push(BoundaryViolation {
                        rule,
                        path: path.to_owned(),
                        line: line.number,
                        pattern,
                        text: line.text.trim().to_owned(),
                    });
                }
            }
        }
    }
}

fn assert_no_semantic_references_in_paths(
    rule_name: &'static str,
    path_suffixes: &[&str],
    forbidden_prefixes: &[&str],
    forbidden_segments: &[&str],
) {
    let repo_root = repo_root();
    let mut violations = Vec::new();

    for path_suffix in path_suffixes {
        let root = repo_root.join(path_suffix);
        for path in rust_files_for_path(&root) {
            if is_test_only_path(&path) {
                continue;
            }

            let source = fs::read_to_string(&path).unwrap_or_else(|error| {
                panic!("failed to read {}: {error}", path.display());
            });
            let relative_path = relative_path(&repo_root, &path);
            for reference in
                rust_semantic_references(&source)
                    .paths
                    .into_iter()
                    .filter(|reference| {
                        semantic_path_is_forbidden(
                            reference,
                            forbidden_prefixes,
                            forbidden_segments,
                        )
                    })
            {
                violations.push(format!("{relative_path}: {reference}"));
            }
        }
    }

    assert!(
        violations.is_empty(),
        "{rule_name}:\n{}",
        violations.join("\n")
    );
}

fn semantic_path_is_forbidden(
    path: &str,
    forbidden_prefixes: &[&str],
    forbidden_segments: &[&str],
) -> bool {
    forbidden_prefixes
        .iter()
        .any(|prefix| path == *prefix || path.starts_with(&format!("{prefix}::")))
        || path.split("::").any(|segment| {
            forbidden_segments
                .iter()
                .any(|forbidden| segment.contains(forbidden))
        })
}

fn production_call_expression_names(source: &str) -> Vec<String> {
    let syntax = syn::parse_file(source)
        .unwrap_or_else(|error| panic!("architecture source must parse as Rust: {error}"));
    let mut visitor = CallExpressionVisitor::default();
    visitor.visit_file(&syntax);
    normalized_call_names(visitor.names)
}

fn named_function_call_expression_names(source: &str, function_name: &str) -> Vec<String> {
    let syntax = syn::parse_file(source)
        .unwrap_or_else(|error| panic!("architecture source must parse as Rust: {error}"));
    let mut visitor = CallExpressionVisitor::default();
    let mut match_count = 0;

    for item in &syntax.items {
        match item {
            syn::Item::Fn(function)
                if function.sig.ident == function_name && !item_is_test_only(item) =>
            {
                match_count += 1;
                visitor.visit_block(&function.block);
            }
            syn::Item::Impl(item_impl) if !item_is_test_only(item) => {
                for impl_item in &item_impl.items {
                    let syn::ImplItem::Fn(function) = impl_item else {
                        continue;
                    };
                    if function.sig.ident == function_name
                        && !impl_item_attributes(impl_item).is_some_and(attributes_are_test_only)
                    {
                        match_count += 1;
                        visitor.visit_block(&function.block);
                    }
                }
            }
            _ => {}
        }
    }

    assert_eq!(
        match_count, 1,
        "architecture source should define one production function named {function_name}"
    );
    normalized_call_names(visitor.names)
}

fn reachable_callable_expression_names(source: &str, entrypoint: &str) -> Vec<String> {
    let syntax = syn::parse_file(source)
        .unwrap_or_else(|error| panic!("architecture source must parse as Rust: {error}"));
    let mut callables = HashMap::<String, Vec<&syn::Block>>::new();
    for item in &syntax.items {
        match item {
            syn::Item::Fn(function) if !item_is_test_only(item) => {
                callables
                    .entry(function.sig.ident.to_string())
                    .or_default()
                    .push(&function.block);
            }
            syn::Item::Impl(item_impl) if !item_is_test_only(item) => {
                for impl_item in &item_impl.items {
                    let syn::ImplItem::Fn(function) = impl_item else {
                        continue;
                    };
                    if !impl_item_attributes(impl_item).is_some_and(attributes_are_test_only) {
                        callables
                            .entry(function.sig.ident.to_string())
                            .or_default()
                            .push(&function.block);
                    }
                }
            }
            _ => {}
        }
    }
    assert!(
        callables.contains_key(entrypoint),
        "architecture source should define production entrypoint {entrypoint}"
    );

    let mut visited = HashSet::new();
    let mut calls = Vec::new();
    collect_reachable_callable_expressions(entrypoint, &callables, &mut visited, &mut calls);
    normalized_call_names(calls)
}

fn collect_reachable_callable_expressions(
    callable_name: &str,
    callables: &HashMap<String, Vec<&syn::Block>>,
    visited: &mut HashSet<String>,
    calls: &mut Vec<String>,
) {
    let blocks = callables
        .get(callable_name)
        .unwrap_or_else(|| panic!("reachable callable {callable_name} should exist"));
    for (index, block) in blocks.iter().enumerate() {
        if !visited.insert(format!("{callable_name}#{index}")) {
            continue;
        }
        let mut visitor = CallExpressionVisitor::default();
        visitor.visit_block(block);
        let CallExpressionVisitor {
            names,
            callable_candidates,
        } = visitor;
        calls.extend(names);

        for candidate in callable_candidates {
            if callables.contains_key(&candidate) {
                collect_reachable_callable_expressions(&candidate, callables, visited, calls);
            }
        }
    }
}

fn normalized_call_names(mut names: Vec<String>) -> Vec<String> {
    names.sort();
    names.dedup();
    names
}

#[derive(Default)]
struct CallExpressionVisitor {
    names: Vec<String>,
    callable_candidates: Vec<String>,
}

impl<'ast> Visit<'ast> for CallExpressionVisitor {
    fn visit_item(&mut self, item: &'ast syn::Item) {
        if item_is_test_only(item) {
            return;
        }
        visit::visit_item(self, item);
    }

    fn visit_impl_item(&mut self, item: &'ast syn::ImplItem) {
        if impl_item_attributes(item).is_some_and(attributes_are_test_only) {
            return;
        }
        visit::visit_impl_item(self, item);
    }

    fn visit_expr_call(&mut self, expression: &'ast syn::ExprCall) {
        if let syn::Expr::Path(function_path) = expression.func.as_ref()
            && let Some(segment) = function_path.path.segments.last()
        {
            let name = segment.ident.to_string();
            self.names.push(name.clone());
            self.callable_candidates.push(name);
        }
        visit::visit_expr_call(self, expression);
    }

    fn visit_expr_method_call(&mut self, expression: &'ast syn::ExprMethodCall) {
        let name = expression.method.to_string();
        self.names.push(name.clone());
        self.callable_candidates.push(name);
        visit::visit_expr_method_call(self, expression);
    }

    fn visit_expr_path(&mut self, expression: &'ast syn::ExprPath) {
        if let Some(segment) = expression.path.segments.last() {
            let name = segment.ident.to_string();
            self.names.push(name.clone());
            self.callable_candidates.push(name);
        }
        visit::visit_expr_path(self, expression);
    }
}

fn rust_crate_references(source: &str) -> Vec<CrateReference> {
    crate_references_in_syntax(&parse_architecture_source(source))
}

fn parse_architecture_source(source: &str) -> syn::File {
    syn::parse_file(source)
        .unwrap_or_else(|error| panic!("architecture source must parse as Rust: {error}"))
}

fn crate_references_in_syntax(syntax: &syn::File) -> Vec<CrateReference> {
    let mut visitor = CrateReferenceVisitor::default();
    visitor.visit_file(syntax);
    visitor.references.sort_by(|left, right| {
        left.line
            .cmp(&right.line)
            .then_with(|| left.path.cmp(&right.path))
    });
    visitor.references.dedup();
    visitor.references
}

#[derive(Default)]
struct RustSemanticReferences {
    paths: Vec<String>,
}

fn rust_semantic_references(source: &str) -> RustSemanticReferences {
    collect_rust_semantic_references(source, false)
}

fn rust_semantic_references_including_tests(source: &str) -> RustSemanticReferences {
    collect_rust_semantic_references(source, true)
}

fn collect_rust_semantic_references(source: &str, include_tests: bool) -> RustSemanticReferences {
    let syntax = syn::parse_file(source)
        .unwrap_or_else(|error| panic!("architecture source must parse as Rust: {error}"));
    let mut visitor = RustSemanticReferenceVisitor {
        include_tests,
        ..Default::default()
    };
    visitor.visit_file(&syntax);
    expand_semantic_alias_paths(&mut visitor.references.paths, &visitor.aliases);
    visitor.references.paths.sort();
    visitor.references.paths.dedup();
    visitor.references
}

fn expand_semantic_alias_paths(paths: &mut Vec<String>, aliases: &[(String, String)]) {
    for _ in 0..=aliases.len() {
        let mut additions = Vec::new();
        for path in paths.iter() {
            let (root, suffix) = path
                .split_once("::")
                .map_or((path.as_str(), None), |(root, suffix)| (root, Some(suffix)));
            for (alias, original) in aliases {
                if root != alias {
                    continue;
                }
                let expanded = suffix.map_or_else(
                    || original.clone(),
                    |suffix| format!("{original}::{suffix}"),
                );
                if !paths.contains(&expanded) && !additions.contains(&expanded) {
                    additions.push(expanded);
                }
            }
        }
        if additions.is_empty() {
            break;
        }
        paths.extend(additions);
    }
}

#[derive(Default)]
struct RustSemanticReferenceVisitor {
    include_tests: bool,
    references: RustSemanticReferences,
    aliases: Vec<(String, String)>,
}

impl<'ast> Visit<'ast> for RustSemanticReferenceVisitor {
    fn visit_item(&mut self, item: &'ast syn::Item) {
        if !self.include_tests && item_is_test_only(item) {
            return;
        }
        visit::visit_item(self, item);
    }

    fn visit_arm(&mut self, arm: &'ast syn::Arm) {
        if !self.include_tests && attributes_are_test_only(&arm.attrs) {
            return;
        }
        visit::visit_arm(self, arm);
    }

    fn visit_impl_item(&mut self, item: &'ast syn::ImplItem) {
        if !self.include_tests && impl_item_attributes(item).is_some_and(attributes_are_test_only) {
            return;
        }
        visit::visit_impl_item(self, item);
    }

    fn visit_trait_item(&mut self, item: &'ast syn::TraitItem) {
        if !self.include_tests && trait_item_attributes(item).is_some_and(attributes_are_test_only)
        {
            return;
        }
        visit::visit_trait_item(self, item);
    }

    fn visit_foreign_item(&mut self, item: &'ast syn::ForeignItem) {
        if !self.include_tests
            && foreign_item_attributes(item).is_some_and(attributes_are_test_only)
        {
            return;
        }
        visit::visit_foreign_item(self, item);
    }

    fn visit_item_use(&mut self, item: &'ast syn::ItemUse) {
        collect_semantic_use_paths(
            &item.tree,
            &mut Vec::new(),
            &mut self.references.paths,
            &mut self.aliases,
        );
    }

    fn visit_path(&mut self, path: &'ast syn::Path) {
        self.references.paths.push(
            path.segments
                .iter()
                .map(|segment| segment.ident.to_string())
                .collect::<Vec<_>>()
                .join("::"),
        );
        visit::visit_path(self, path);
    }

    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        self.references.paths.push(call.method.to_string());
        visit::visit_expr_method_call(self, call);
    }
}

fn collect_semantic_use_paths(
    tree: &syn::UseTree,
    prefix: &mut Vec<String>,
    references: &mut Vec<String>,
    aliases: &mut Vec<(String, String)>,
) {
    match tree {
        syn::UseTree::Path(path) => {
            prefix.push(path.ident.to_string());
            collect_semantic_use_paths(&path.tree, prefix, references, aliases);
            prefix.pop();
        }
        syn::UseTree::Name(name) => {
            prefix.push(name.ident.to_string());
            references.push(prefix.join("::"));
            prefix.pop();
        }
        syn::UseTree::Rename(rename) => {
            // In a grouped import, `self as name` names the parent module itself.
            let original = if rename.ident == "self" && !prefix.is_empty() {
                prefix.join("::")
            } else {
                prefix.push(rename.ident.to_string());
                let original = prefix.join("::");
                prefix.pop();
                original
            };
            references.push(original.clone());
            aliases.push((rename.rename.to_string(), original));
        }
        syn::UseTree::Glob(_) => {
            references.push(prefix.join("::"));
        }
        syn::UseTree::Group(group) => {
            for item in &group.items {
                collect_semantic_use_paths(item, prefix, references, aliases);
            }
        }
    }
}

#[derive(Default)]
struct CrateReferenceVisitor {
    references: Vec<CrateReference>,
}

impl<'ast> Visit<'ast> for CrateReferenceVisitor {
    fn visit_item(&mut self, item: &'ast syn::Item) {
        if item_is_test_only(item) {
            return;
        }
        visit::visit_item(self, item);
    }

    fn visit_impl_item(&mut self, item: &'ast syn::ImplItem) {
        if impl_item_attributes(item).is_some_and(attributes_are_test_only) {
            return;
        }
        visit::visit_impl_item(self, item);
    }

    fn visit_trait_item(&mut self, item: &'ast syn::TraitItem) {
        if trait_item_attributes(item).is_some_and(attributes_are_test_only) {
            return;
        }
        visit::visit_trait_item(self, item);
    }

    fn visit_foreign_item(&mut self, item: &'ast syn::ForeignItem) {
        if foreign_item_attributes(item).is_some_and(attributes_are_test_only) {
            return;
        }
        visit::visit_foreign_item(self, item);
    }

    fn visit_item_use(&mut self, item: &'ast syn::ItemUse) {
        collect_use_tree_references(&item.tree, &mut Vec::new(), &mut self.references);
    }

    fn visit_path(&mut self, path: &'ast syn::Path) {
        let segments = path
            .segments
            .iter()
            .map(|segment| segment.ident.to_string())
            .collect::<Vec<_>>();
        if path.leading_colon.is_none()
            && segments.len() > 1
            && segments.first().is_some_and(|root| root == "crate")
        {
            self.references.push(CrateReference {
                line: path.span().start().line,
                path: segments.join("::"),
            });
        }
        visit::visit_path(self, path);
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        collect_macro_token_references(&mac.tokens, &mut self.references);
        visit::visit_macro(self, mac);
    }
}

fn collect_macro_token_references(tokens: &TokenStream, references: &mut Vec<CrateReference>) {
    let tokens = tokens.clone().into_iter().collect::<Vec<_>>();

    for token in &tokens {
        if let TokenTree::Group(group) = token {
            collect_macro_token_references(&group.stream(), references);
        }
    }

    for (index, token) in tokens.iter().enumerate() {
        let TokenTree::Ident(root) = token else {
            continue;
        };
        if root != "crate" {
            continue;
        }

        collect_rooted_token_path(
            &tokens,
            index + 1,
            vec![root.to_string()],
            root.span().start().line,
            references,
        );
    }
}

fn collect_rooted_token_path(
    tokens: &[TokenTree],
    mut cursor: usize,
    mut segments: Vec<String>,
    line: usize,
    references: &mut Vec<CrateReference>,
) {
    while token_pair_is_path_separator(tokens, cursor) {
        match tokens.get(cursor + 2) {
            Some(TokenTree::Ident(segment)) => {
                segments.push(segment.to_string());
                cursor += 3;
            }
            Some(TokenTree::Punct(punct)) if punct.as_char() == '*' => {
                segments.push("*".to_string());
                cursor += 3;
            }
            Some(TokenTree::Group(group)) => {
                collect_grouped_token_paths(&group.stream(), &segments, line, references);
                return;
            }
            _ => break,
        }
    }

    if segments.len() > 1 {
        references.push(CrateReference {
            line,
            path: segments.join("::"),
        });
    }
}

fn collect_grouped_token_paths(
    tokens: &TokenStream,
    prefix: &[String],
    line: usize,
    references: &mut Vec<CrateReference>,
) {
    let tokens = tokens.clone().into_iter().collect::<Vec<_>>();
    let mut branch_start = 0usize;

    for branch_end in (0..=tokens.len()).filter(|index| {
        *index == tokens.len()
            || matches!(tokens.get(*index), Some(TokenTree::Punct(punct)) if punct.as_char() == ',')
    }) {
        let branch = &tokens[branch_start..branch_end];
        if let Some(TokenTree::Ident(segment)) = branch.first() {
            let mut segments = prefix.to_vec();
            if segment != "self" {
                segments.push(segment.to_string());
            }
            collect_rooted_token_path(branch, 1, segments, line, references);
        } else if matches!(branch.first(), Some(TokenTree::Punct(punct)) if punct.as_char() == '*')
        {
            let mut segments = prefix.to_vec();
            segments.push("*".to_string());
            references.push(CrateReference {
                line,
                path: segments.join("::"),
            });
        }
        branch_start = branch_end + 1;
    }
}

fn token_pair_is_path_separator(tokens: &[TokenTree], start: usize) -> bool {
    matches!(tokens.get(start), Some(TokenTree::Punct(punct)) if punct.as_char() == ':')
        && matches!(tokens.get(start + 1), Some(TokenTree::Punct(punct)) if punct.as_char() == ':')
}

fn collect_use_tree_references(
    tree: &syn::UseTree,
    prefix: &mut Vec<String>,
    references: &mut Vec<CrateReference>,
) {
    match tree {
        syn::UseTree::Path(path) => {
            prefix.push(path.ident.to_string());
            collect_use_tree_references(&path.tree, prefix, references);
            prefix.pop();
        }
        syn::UseTree::Name(name) => {
            prefix.push(name.ident.to_string());
            push_use_reference(prefix, name.ident.span().start().line, references);
            prefix.pop();
        }
        syn::UseTree::Rename(rename) => {
            prefix.push(rename.ident.to_string());
            push_use_reference(prefix, rename.ident.span().start().line, references);
            prefix.pop();
        }
        syn::UseTree::Glob(glob) => {
            prefix.push("*".to_string());
            push_use_reference(prefix, glob.star_token.span.start().line, references);
            prefix.pop();
        }
        syn::UseTree::Group(group) => {
            for item in &group.items {
                collect_use_tree_references(item, prefix, references);
            }
        }
    }
}

fn push_use_reference(segments: &[String], line: usize, references: &mut Vec<CrateReference>) {
    if segments.first().is_some_and(|root| root == "crate") {
        references.push(CrateReference {
            line,
            path: segments.join("::"),
        });
    }
}

fn verify_native_client_event_contract(
    native_client_contract: &str,
    native_facade: &str,
) -> Result<(), String> {
    let contract_syntax = syn::parse_file(native_client_contract)
        .map_err(|error| format!("native client contract must parse: {error}"))?;
    let facade_syntax = syn::parse_file(native_facade)
        .map_err(|error| format!("native client facade must parse: {error}"))?;
    let client_events = contract_syntax
        .items
        .iter()
        .filter_map(|item| match item {
            syn::Item::Enum(item)
                if item.ident == "NativeClientEvent" && !attributes_are_test_only(&item.attrs) =>
            {
                Some(item)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    let [client_events] = client_events.as_slice() else {
        return Err(format!(
            "expected one production NativeClientEvent enum, found {}",
            client_events.len()
        ));
    };
    let expected_routes = client_events
        .variants
        .iter()
        .filter(|variant| !attributes_are_test_only(&variant.attrs))
        .map(|variant| variant.ident.to_string())
        .collect::<HashSet<_>>();

    let dispatch_methods = inherent_impl_methods(
        &facade_syntax,
        "NativeClientRuntime",
        "dispatch_client_event",
    );
    let [dispatch] = dispatch_methods.as_slice() else {
        return Err(format!(
            "expected one NativeClientRuntime::dispatch_client_event, found {}",
            dispatch_methods.len()
        ));
    };
    let event_matches = dispatch
        .block
        .stmts
        .iter()
        .filter_map(|statement| match statement {
            syn::Stmt::Expr(syn::Expr::Match(expression), None)
                if expression_is_simple_path(expression.expr.as_ref(), &["event"]) =>
            {
                Some(expression)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    let [event_match] = event_matches.as_slice() else {
        return Err(format!(
            "dispatch_client_event must contain one direct `match event`, found {}",
            event_matches.len()
        ));
    };
    let mut actual_routes = HashSet::new();
    for arm in &event_match.arms {
        if attributes_are_test_only(&arm.attrs) {
            continue;
        }
        if arm.guard.is_some() {
            return Err(format!(
                "NativeClientEvent arm at line {} must not use a match guard",
                arm.span().start().line
            ));
        }
        for variant in exact_enum_pattern_variants(&arm.pat, "NativeClientEvent")
            .map_err(|error| format!("NativeClientEvent router {error}"))?
        {
            if !actual_routes.insert(variant.clone()) {
                return Err(format!(
                    "NativeClientEvent::{variant} must appear in exactly one dispatch arm"
                ));
            }
        }
    }
    if actual_routes != expected_routes {
        return Err(format!(
            "NativeClientEvent dispatch arms must exactly cover the enum ({})",
            core_effect_set_difference(&actual_routes, &expected_routes)
        ));
    }
    Ok(())
}

fn verify_client_runtime_api_boundary(
    core_module: &str,
    runtime_module: &str,
    driver: &str,
    mailbox: &str,
    native_facade: &str,
) -> Result<(), String> {
    let core_syntax =
        syn::parse_file(core_module).map_err(|error| format!("core module must parse: {error}"))?;
    let runtime_item = core_syntax
        .items
        .iter()
        .find_map(|item| match item {
            syn::Item::Mod(item) if item.ident == "runtime" => Some(item),
            _ => None,
        })
        .ok_or_else(|| "core module must declare runtime".to_string())?;
    if !visibility_is_restricted_to(&runtime_item.vis, &["crate"]) {
        return Err("core::runtime module must be restricted to pub(crate)".to_string());
    }

    let runtime_syntax = syn::parse_file(runtime_module)
        .map_err(|error| format!("runtime module must parse: {error}"))?;
    let driver_module = runtime_syntax
        .items
        .iter()
        .find_map(|item| match item {
            syn::Item::Mod(item) if item.ident == "driver" => Some(item),
            _ => None,
        })
        .ok_or_else(|| "runtime module must declare driver".to_string())?;
    if !matches!(driver_module.vis, syn::Visibility::Inherited) {
        return Err("raw runtime driver module must remain private".to_string());
    }
    let runtime_reexports = runtime_syntax
        .items
        .iter()
        .filter_map(|item| match item {
            syn::Item::Use(item) => Some(item),
            _ => None,
        })
        .collect::<Vec<_>>();
    if runtime_reexports.len() != 2
        || runtime_reexports
            .iter()
            .any(|item| !visibility_is_restricted_to(&item.vis, &["crate"]))
    {
        return Err(
            "raw runtime types and mailbox must have exactly two pub(crate) re-exports".to_string(),
        );
    }

    let driver_syntax =
        syn::parse_file(driver).map_err(|error| format!("runtime driver must parse: {error}"))?;
    let runtime_struct = driver_syntax
        .items
        .iter()
        .find_map(|item| match item {
            syn::Item::Struct(item) if item.ident == "CoreRuntime" => Some(item),
            _ => None,
        })
        .ok_or_else(|| "runtime driver must define CoreRuntime".to_string())?;
    if !visibility_is_restricted_to(&runtime_struct.vis, &["crate"]) {
        return Err("CoreRuntime visibility must remain pub(crate)".to_string());
    }
    let executor_trait = driver_syntax
        .items
        .iter()
        .find_map(|item| match item {
            syn::Item::Trait(item) if item.ident == "CoreEffectExecutor" => Some(item),
            _ => None,
        })
        .ok_or_else(|| "runtime driver must define CoreEffectExecutor".to_string())?;
    if !visibility_is_restricted_to(&executor_trait.vis, &["crate"]) {
        return Err("CoreEffectExecutor visibility must remain pub(crate)".to_string());
    }

    let expected_runtime_api = [
        "bind_parallel_mode_source",
        "dispatch_command",
        "dispatch_input",
        // plan 18 K3-5: the kernel host reads whether core work remains before it unloads an idle kernel.
        "has_remaining_work",
        // #3934: the host sends an effect that must not repeat only after its record is stored.
        "hold_effects_until_recorded",
        // plan 19 Q2-4: the other kernel inboxes wake the host wait on the core mailbox.
        "input_waker",
        "new",
        // plan 19 Q3-4: the host sleeps until the next clock deadline of core.
        "next_deadline",
        // plan 19 Q2-2: the host asks for the next post-turn step after every dispatch.
        "next_post_turn_host_step",
        "poll_pending_input",
        // #3934
        "run_held_effect",
        "snapshot",
        // plan 18 K2-6: the host starts GitHub review setup after the startup checks succeed.
        "startup_ready_workspace",
        // #3934
        "take_held_effects",
        // plan 19 Q3-2: the host drains the kernel records after every dispatch.
        "take_kernel_records",
        "wait_pending_input",
    ];
    let mut actual_runtime_api = Vec::new();
    for item in &driver_syntax.items {
        if item_is_test_only(item) {
            continue;
        }
        let syn::Item::Impl(item_impl) = item else {
            continue;
        };
        let implements_core_runtime = matches!(
            item_impl.self_ty.as_ref(),
            syn::Type::Path(type_path)
                if type_path.qself.is_none()
                    && type_path.path.segments.last().is_some_and(|segment| {
                        segment.ident == "CoreRuntime"
                    })
        );
        if item_impl.trait_.is_some() || !implements_core_runtime {
            continue;
        }
        for impl_item in &item_impl.items {
            let syn::ImplItem::Fn(method) = impl_item else {
                continue;
            };
            if attributes_are_test_only(&method.attrs) {
                continue;
            }
            if matches!(method.vis, syn::Visibility::Public(_)) {
                return Err(format!(
                    "CoreRuntime::{} must not be publicly reachable",
                    method.sig.ident
                ));
            }
            if visibility_is_restricted_to(&method.vis, &["crate"]) {
                actual_runtime_api.push(method.sig.ident.to_string());
            }
        }
    }
    actual_runtime_api.sort();
    if actual_runtime_api != expected_runtime_api {
        return Err(format!(
            "CoreRuntime crate API must stay bounded; expected {expected_runtime_api:?}, found {actual_runtime_api:?}"
        ));
    }

    let mailbox_syntax =
        syn::parse_file(mailbox).map_err(|error| format!("runtime mailbox must parse: {error}"))?;
    for type_name in ["CoreInputSender", "CoreInputReceiver"] {
        let item = mailbox_syntax
            .items
            .iter()
            .find_map(|item| match item {
                syn::Item::Struct(item) if item.ident == type_name => Some(item),
                _ => None,
            })
            .ok_or_else(|| format!("runtime mailbox must define {type_name}"))?;
        if !visibility_is_restricted_to(&item.vis, &["crate"]) {
            return Err(format!("{type_name} visibility must remain pub(crate)"));
        }
    }
    let channel = top_level_function(&mailbox_syntax, "core_input_channel");
    if !visibility_is_restricted_to(&channel.vis, &["crate"]) {
        return Err("core_input_channel visibility must remain pub(crate)".to_string());
    }
    let sender_methods = inherent_impl_methods(&mailbox_syntax, "CoreInputSender", "send");
    if sender_methods.len() != 1 || !visibility_is_restricted_to(&sender_methods[0].vis, &["crate"])
    {
        return Err("CoreInputSender::send visibility must remain pub(crate)".to_string());
    }
    if mailbox_syntax.items.iter().any(|item| {
        if item_is_test_only(item) {
            return false;
        }
        let visibility = match item {
            syn::Item::Const(item) => Some(&item.vis),
            syn::Item::Fn(item) => Some(&item.vis),
            syn::Item::Struct(item) => Some(&item.vis),
            _ => None,
        };
        visibility.is_some_and(|visibility| matches!(visibility, syn::Visibility::Public(_)))
    }) {
        return Err("runtime mailbox must expose no public top-level item".to_string());
    }

    let facade_syntax = syn::parse_file(native_facade)
        .map_err(|error| format!("native client facade must parse: {error}"))?;
    // #3552: workspace lookup and supervisor subscription stay inside the kernel.
    // #3933: composition is a sibling of the kernel, so the methods it assembles with are crate-visible. A client
    // cannot reach them: `inbound_adapters_use_only_the_kernel_client_interface` hides the runtime type.
    let expected_facade_api = [
        // Assembly: composition joins a feature that only records events in the host cycle.
        "attach_feature",
        // Assembly: the repository kernel owns one issue collection.
        "attach_issue_collection",
        // plan 19 Q3-1: the repository kernel attaches its event log and restores queued prompts.
        "attach_kernel_event_log",
        // plan 18 K4-9d: the repository kernel holds the lock, so it attaches the stored command executor.
        "attach_stored_commands",
        // Assembly: the repository kernel fixes its primary checkout.
        "bind_repository_workspace",
        "current_parallel_epoch_id_for_workspace",
        // plan 19 Q3-6: the kernel host dispatches a client command with its record and idempotency key.
        "dispatch_client_command",
        "dispatch_client_event",
        // Assembly: the one headless constructor.
        "from_services",
        // Assembly: a feature with one owner refuses a second attachment.
        "has_feature",
        // plan 18 K3-5: read-only check before the gateway unloads an idle kernel.
        "has_remaining_work",
        // plan 19 Q2-4: the kernel host wakes the host wait when a client input arrives.
        "host_waker",
        // plan 19 Q3-3: the kernel host reads the event log for a client's history query.
        "kernel_event_history",
        // plan 18 K4-4: the kernel host reads one operation's state and records for a client's query.
        "kernel_operation",
        // plan 19 Q3-4: the kernel host sleeps until the next clock deadline.
        "next_deadline",
        "parallel_mode_enabled",
        "poll_pending_client_event",
        // #2818: the kernel host records a client turn end the Gateway saw. It never enters core.
        "record_observed_turn_end",
        // plan 19 Q3-4: the kernel host reads the clock after the wait.
        "run_host_cycle_with_clock",
        "snapshot",
        // plan 19 Q3-3b: the kernel host sends the numbered records to its clients.
        "take_published_kernel_records",
    ];
    let read_only_facade_api = [
        "current_parallel_epoch_id_for_workspace",
        "has_feature",
        "has_remaining_work",
        "host_waker",
        "kernel_event_history",
        "kernel_operation",
        "next_deadline",
        "parallel_mode_enabled",
        "snapshot",
    ];
    let mut actual_facade_api = Vec::new();
    for item in &facade_syntax.items {
        if item_is_test_only(item) {
            continue;
        }
        let syn::Item::Impl(item_impl) = item else {
            continue;
        };
        if item_impl.trait_.is_some()
            || !type_is_simple_path(item_impl.self_ty.as_ref(), &["NativeClientRuntime"])
        {
            continue;
        }
        for impl_item in &item_impl.items {
            let syn::ImplItem::Fn(method) = impl_item else {
                continue;
            };
            if attributes_are_test_only(&method.attrs) {
                continue;
            }
            if matches!(method.vis, syn::Visibility::Public(_)) {
                return Err(format!(
                    "NativeClientRuntime::{} must remain crate-private",
                    method.sig.ident
                ));
            }
            if !visibility_is_restricted_to(&method.vis, &["crate"]) {
                continue;
            }
            let method_name = method.sig.ident.to_string();
            if read_only_facade_api.contains(&method_name.as_str()) {
                let receiver = method.sig.receiver().ok_or_else(|| {
                    format!("NativeClientRuntime::{method_name} must receive &self")
                })?;
                if receiver.reference.is_none() || receiver.mutability.is_some() {
                    return Err(format!(
                        "NativeClientRuntime::{method_name} must be read-only"
                    ));
                }
                if matches!(
                    &method.sig.output,
                    syn::ReturnType::Type(_, ty) if matches!(ty.as_ref(), syn::Type::Reference(_))
                ) {
                    return Err(format!(
                        "NativeClientRuntime::{method_name} must return an owned projection"
                    ));
                }
            }
            actual_facade_api.push(method_name);
        }
    }
    actual_facade_api.sort();
    if actual_facade_api != expected_facade_api {
        return Err(format!(
            "NativeClientRuntime API must be dispatch/poll or owned read-only projection only; expected {expected_facade_api:?}, found {actual_facade_api:?}"
        ));
    }

    Ok(())
}

fn verify_app_state_controller_seal(
    app_module: &str,
    controller: &str,
    state: &str,
) -> Result<(), String> {
    let app_syntax = syn::parse_file(app_module)
        .map_err(|error| format!("core app module must parse: {error}"))?;
    reject_production_item_macros("core/app", &app_syntax)?;
    if app_syntax.items.iter().any(|item| {
        matches!(
            item,
            syn::Item::Mod(module)
                if module.ident == "state" && !attributes_are_test_only(&module.attrs)
        )
    }) {
        return Err(
            "core/app must not declare a sibling `state` module beside CoreController".to_string(),
        );
    }
    if app_syntax.items.iter().any(|item| {
        matches!(
            item,
            syn::Item::Use(item)
                if !attributes_are_test_only(&item.attrs)
                    && use_tree_mentions_identifier(&item.tree, "AppState")
        )
    }) {
        return Err("core/app must not import or re-export AppState".to_string());
    }

    let controller_syntax = syn::parse_file(controller)
        .map_err(|error| format!("CoreController source must parse: {error}"))?;
    reject_production_item_macros("CoreController", &controller_syntax)?;
    let production_modules = production_module_paths(&controller_syntax);
    let unexpected_modules = production_modules
        .iter()
        .filter(|path| path.as_str() != "state")
        .cloned()
        .collect::<Vec<_>>();
    if !unexpected_modules.is_empty() {
        return Err(format!(
            "CoreController must not declare production child modules beside its private `state` child: {unexpected_modules:?}"
        ));
    }
    let state_modules = controller_syntax
        .items
        .iter()
        .filter_map(|item| match item {
            syn::Item::Mod(module)
                if module.ident == "state" && !attributes_are_test_only(&module.attrs) =>
            {
                Some(module)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    let [state_module] = state_modules.as_slice() else {
        return Err(format!(
            "CoreController must declare exactly one state child, found {}",
            state_modules.len()
        ));
    };
    if !matches!(state_module.vis, syn::Visibility::Inherited) || state_module.content.is_some() {
        return Err("CoreController state must remain a private child file module".to_string());
    }

    let state_imports = controller_syntax
        .items
        .iter()
        .filter_map(|item| match item {
            syn::Item::Use(item)
                if !attributes_are_test_only(&item.attrs)
                    && use_tree_mentions_identifier(&item.tree, "AppState") =>
            {
                Some(item)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    let [state_import] = state_imports.as_slice() else {
        return Err(format!(
            "CoreController must import AppState exactly once, found {} imports",
            state_imports.len()
        ));
    };
    if !matches!(state_import.vis, syn::Visibility::Inherited)
        || !use_tree_is_simple_path(&state_import.tree, &["self", "state", "AppState"])
    {
        return Err(
            "CoreController must privately import AppState from self::state::AppState".to_string(),
        );
    }

    let state_syntax =
        syn::parse_file(state).map_err(|error| format!("AppState source must parse: {error}"))?;
    reject_production_item_macros("AppState state child", &state_syntax)?;
    let state_production_modules = production_module_paths(&state_syntax);
    if !state_production_modules.is_empty() {
        return Err(format!(
            "AppState state child must not declare production child modules: {state_production_modules:?}"
        ));
    }
    let app_states = state_syntax
        .items
        .iter()
        .filter_map(|item| match item {
            syn::Item::Struct(item)
                if item.ident == "AppState" && !attributes_are_test_only(&item.attrs) =>
            {
                Some(item)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    let [app_state] = app_states.as_slice() else {
        return Err(format!(
            "state child must define exactly one production AppState, found {}",
            app_states.len()
        ));
    };
    if !visibility_is_restricted_to(&app_state.vis, &["super"]) {
        return Err(
            "AppState visibility must be restricted to its parent CoreController".to_string(),
        );
    }
    let syn::Fields::Named(fields) = &app_state.fields else {
        return Err("AppState must use one named storage field".to_string());
    };
    if fields.named.len() != 1 {
        return Err("AppState must retain exactly one snapshot authority field".to_string());
    }
    let current = fields
        .named
        .first()
        .expect("one AppState field was checked above");
    if current
        .ident
        .as_ref()
        .is_none_or(|ident| ident != "current")
        || !type_is_single_generic_path(&current.ty, "Arc", "AppSnapshot")
    {
        return Err("AppState authority must remain `current: Arc<AppSnapshot>`".to_string());
    }
    if !matches!(current.vis, syn::Visibility::Inherited) {
        return Err("AppState storage field must remain private".to_string());
    }

    for item in &state_syntax.items {
        let syn::Item::Impl(item_impl) = item else {
            continue;
        };
        if item_impl.trait_.is_some()
            || attributes_are_test_only(&item_impl.attrs)
            || !type_is_simple_path(item_impl.self_ty.as_ref(), &["AppState"])
        {
            continue;
        }
        for item in &item_impl.items {
            let syn::ImplItem::Fn(method) = item else {
                continue;
            };
            if attributes_are_test_only(&method.attrs) {
                continue;
            }
            if !matches!(method.vis, syn::Visibility::Inherited)
                && !visibility_is_restricted_to(&method.vis, &["super"])
            {
                return Err(format!(
                    "AppState::{} must remain private or pub(super)",
                    method.sig.ident
                ));
            }
        }
    }

    Ok(())
}

fn visibility_is_restricted_to(visibility: &syn::Visibility, expected: &[&str]) -> bool {
    matches!(
        visibility,
        syn::Visibility::Restricted(restricted)
            if path_is_simple(&restricted.path, expected)
    )
}

fn item_is_test_only(item: &syn::Item) -> bool {
    item_attributes(item).is_some_and(attributes_are_test_only)
}

fn production_module_paths(syntax: &syn::File) -> Vec<String> {
    let mut visitor = ProductionModulePathVisitor::default();
    visitor.visit_file(syntax);
    visitor.paths
}

fn reject_production_item_macros(label: &str, syntax: &syn::File) -> Result<(), String> {
    let mut visitor = ProductionItemMacroVisitor::default();
    visitor.visit_file(syntax);
    if visitor.names.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "{label} must not contain production item macros: {:?}",
            visitor.names
        ))
    }
}

#[derive(Default)]
struct ProductionItemMacroVisitor {
    names: Vec<String>,
}

const SEALED_SOURCE_ALLOWED_MACROS: &[&str] = &[
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "eprintln",
    "format",
    "matches",
    "panic",
    "println",
    "todo",
    "unimplemented",
    "unreachable",
    "vec",
];

const SEALED_SOURCE_ALLOWED_ATTRIBUTES: &[&str] = &[
    "allow",
    "cfg",
    "cold",
    "deny",
    "deprecated",
    "doc",
    "expect",
    "forbid",
    "inline",
    "must_use",
    "non_exhaustive",
    "repr",
    "warn",
];

const SEALED_SOURCE_ALLOWED_DERIVES: &[&str] = &[
    "Clone",
    "Copy",
    "Debug",
    "Default",
    "Eq",
    "Hash",
    "Ord",
    "PartialEq",
    "PartialOrd",
];

fn macro_name(expression: &syn::Macro) -> String {
    expression
        .path
        .segments
        .last()
        .map(|segment| segment.ident.to_string())
        .unwrap_or_else(|| "<anonymous>".to_string())
}

fn syn_path_name(path: &syn::Path) -> String {
    path.segments
        .iter()
        .map(|segment| segment.ident.to_string())
        .collect::<Vec<_>>()
        .join("::")
}

fn sealed_source_macro_is_allowed(expression: &syn::Macro) -> bool {
    expression.path.leading_colon.is_none()
        && expression.path.segments.len() == 1
        && SEALED_SOURCE_ALLOWED_MACROS.contains(&macro_name(expression).as_str())
        && !macro_tokens_contain_sealed_source_escape(&expression.tokens)
}

fn sealed_source_attribute_is_allowed(attribute: &syn::Attribute) -> bool {
    if attribute.path().is_ident("derive") {
        return attribute
            .parse_args_with(
                syn::punctuated::Punctuated::<syn::Path, syn::Token![,]>::parse_terminated,
            )
            .is_ok_and(|derives| {
                derives.iter().all(|derive| {
                    derive.leading_colon.is_none()
                        && derive.segments.len() == 1
                        && SEALED_SOURCE_ALLOWED_DERIVES
                            .contains(&derive.segments[0].ident.to_string().as_str())
                })
            });
    }
    attribute.path().leading_colon.is_none()
        && attribute.path().segments.len() == 1
        && SEALED_SOURCE_ALLOWED_ATTRIBUTES
            .contains(&attribute.path().segments[0].ident.to_string().as_str())
}

fn macro_tokens_contain_sealed_source_escape(tokens: &TokenStream) -> bool {
    let token_trees = tokens.clone().into_iter().collect::<Vec<_>>();
    if token_trees.windows(3).any(|window| {
        matches!(
            window,
            [
                TokenTree::Ident(_),
                TokenTree::Punct(bang),
                next,
            ] if bang.as_char() == '!'
                && !matches!(next, TokenTree::Punct(equals) if equals.as_char() == '=')
        )
    }) || matches!(
        token_trees.as_slice(),
        [.., TokenTree::Ident(_), TokenTree::Punct(bang)] if bang.as_char() == '!'
    ) {
        return true;
    }
    for token in tokens.clone() {
        let TokenTree::Group(group) = token else {
            continue;
        };
        let group_tokens = TokenStream::from(TokenTree::Group(group.clone()));
        if group.delimiter() == proc_macro2::Delimiter::Brace
            && let Ok(block) = syn::parse2::<syn::Block>(group_tokens)
        {
            if block.stmts.iter().any(
                |statement| matches!(statement, syn::Stmt::Item(item) if !item_is_test_only(item)),
            ) {
                return true;
            }
            let mut nested_macros = ProductionItemMacroVisitor::default();
            nested_macros.visit_block(&block);
            if !nested_macros.names.is_empty() {
                return true;
            }
        }
        if macro_tokens_contain_sealed_source_escape(&group.stream()) {
            return true;
        }
    }
    macro_token_identifiers(tokens).contains("AppState")
}

fn use_tree_can_shadow_allowed_macro(tree: &syn::UseTree) -> bool {
    match tree {
        syn::UseTree::Path(path) => use_tree_can_shadow_allowed_macro(path.tree.as_ref()),
        syn::UseTree::Name(name) => {
            SEALED_SOURCE_ALLOWED_MACROS.contains(&name.ident.to_string().as_str())
        }
        syn::UseTree::Rename(rename) => {
            SEALED_SOURCE_ALLOWED_MACROS.contains(&rename.rename.to_string().as_str())
        }
        syn::UseTree::Group(group) => group.items.iter().any(use_tree_can_shadow_allowed_macro),
        syn::UseTree::Glob(_) => true,
    }
}

impl<'ast> Visit<'ast> for ProductionItemMacroVisitor {
    fn visit_item(&mut self, item: &'ast syn::Item) {
        if item_is_test_only(item) {
            return;
        }
        if let Some(attributes) = item_attributes(item) {
            for attribute in attributes {
                if !sealed_source_attribute_is_allowed(attribute) {
                    self.names.push(format!(
                        "procedural attribute `{}`",
                        syn_path_name(attribute.path())
                    ));
                }
            }
        }
        visit::visit_item(self, item);
    }

    fn visit_impl_item(&mut self, item: &'ast syn::ImplItem) {
        if impl_item_attributes(item).is_some_and(attributes_are_test_only) {
            return;
        }
        if let Some(attributes) = impl_item_attributes(item) {
            for attribute in attributes {
                if !sealed_source_attribute_is_allowed(attribute) {
                    self.names.push(format!(
                        "procedural attribute `{}`",
                        syn_path_name(attribute.path())
                    ));
                }
            }
        }
        visit::visit_impl_item(self, item);
    }

    fn visit_item_macro(&mut self, item: &'ast syn::ItemMacro) {
        let name = item
            .ident
            .as_ref()
            .map(ToString::to_string)
            .unwrap_or_else(|| macro_name(&item.mac));
        self.names.push(name);
    }

    fn visit_item_use(&mut self, item: &'ast syn::ItemUse) {
        if use_tree_can_shadow_allowed_macro(&item.tree) {
            self.names.push("macro-shadowing use".to_string());
        }
    }

    fn visit_stmt_macro(&mut self, statement: &'ast syn::StmtMacro) {
        if attributes_are_test_only(&statement.attrs) {
            return;
        }
        if !sealed_source_macro_is_allowed(&statement.mac) {
            self.names.push(macro_name(&statement.mac));
        }
    }

    fn visit_expr_macro(&mut self, expression: &'ast syn::ExprMacro) {
        if attributes_are_test_only(&expression.attrs) {
            return;
        }
        if !sealed_source_macro_is_allowed(&expression.mac) {
            self.names.push(macro_name(&expression.mac));
        }
    }
}

#[derive(Default)]
struct ProductionModulePathVisitor {
    parents: Vec<String>,
    paths: Vec<String>,
}

impl<'ast> Visit<'ast> for ProductionModulePathVisitor {
    fn visit_item_mod(&mut self, module: &'ast syn::ItemMod) {
        if attributes_are_test_only(&module.attrs) {
            return;
        }
        self.parents.push(module.ident.to_string());
        self.paths.push(self.parents.join("::"));
        visit::visit_item_mod(self, module);
        self.parents.pop();
    }
}

fn attributes_are_test_only(attributes: &[syn::Attribute]) -> bool {
    attributes.iter().any(|attribute| {
        attribute.path().is_ident("cfg")
            && attribute
                .meta
                .require_list()
                .is_ok_and(|list| list.tokens.to_string() == "test")
    })
}

fn item_attributes(item: &syn::Item) -> Option<&[syn::Attribute]> {
    Some(match item {
        syn::Item::Const(item) => &item.attrs,
        syn::Item::Enum(item) => &item.attrs,
        syn::Item::ExternCrate(item) => &item.attrs,
        syn::Item::Fn(item) => &item.attrs,
        syn::Item::ForeignMod(item) => &item.attrs,
        syn::Item::Impl(item) => &item.attrs,
        syn::Item::Macro(item) => &item.attrs,
        syn::Item::Mod(item) => &item.attrs,
        syn::Item::Static(item) => &item.attrs,
        syn::Item::Struct(item) => &item.attrs,
        syn::Item::Trait(item) => &item.attrs,
        syn::Item::TraitAlias(item) => &item.attrs,
        syn::Item::Type(item) => &item.attrs,
        syn::Item::Union(item) => &item.attrs,
        syn::Item::Use(item) => &item.attrs,
        syn::Item::Verbatim(_) => return None,
        _ => return None,
    })
}

fn impl_item_attributes(item: &syn::ImplItem) -> Option<&[syn::Attribute]> {
    Some(match item {
        syn::ImplItem::Const(item) => &item.attrs,
        syn::ImplItem::Fn(item) => &item.attrs,
        syn::ImplItem::Type(item) => &item.attrs,
        syn::ImplItem::Macro(item) => &item.attrs,
        syn::ImplItem::Verbatim(_) => return None,
        _ => return None,
    })
}

fn trait_item_attributes(item: &syn::TraitItem) -> Option<&[syn::Attribute]> {
    Some(match item {
        syn::TraitItem::Const(item) => &item.attrs,
        syn::TraitItem::Fn(item) => &item.attrs,
        syn::TraitItem::Type(item) => &item.attrs,
        syn::TraitItem::Macro(item) => &item.attrs,
        syn::TraitItem::Verbatim(_) => return None,
        _ => return None,
    })
}

fn foreign_item_attributes(item: &syn::ForeignItem) -> Option<&[syn::Attribute]> {
    Some(match item {
        syn::ForeignItem::Fn(item) => &item.attrs,
        syn::ForeignItem::Static(item) => &item.attrs,
        syn::ForeignItem::Type(item) => &item.attrs,
        syn::ForeignItem::Macro(item) => &item.attrs,
        syn::ForeignItem::Verbatim(_) => return None,
        _ => return None,
    })
}

fn crate_reference_matches_prefix(reference: &str, prefix: &str) -> bool {
    let prefix = prefix.trim_end_matches(':');
    reference == prefix || reference.starts_with(&format!("{prefix}::"))
}

fn source_line(source: &str, line: usize) -> String {
    source
        .lines()
        .nth(line.saturating_sub(1))
        .unwrap_or_default()
        .trim()
        .to_string()
}

fn inbound_outbound_boundary_rule() -> BoundaryRule {
    BoundaryRule {
        name: "inbound adapters must not pull outbound adapters outside explicit composition roots",
        root: "src/adapter/inbound",
        fix: "take the port from src/composition or src/application instead of constructing the outbound adapter here",
        forbidden_patterns: &["crate::adapter::outbound::"],
    }
}

fn collect_pattern_debts(rules: &[PatternDebtRule]) -> Vec<TemporaryDebt> {
    let repo_root = repo_root();
    let mut debts = Vec::new();

    for rule in rules {
        let path = repo_root.join(rule.path_suffix);
        let source = fs::read_to_string(&path).unwrap_or_else(|error| {
            panic!("failed to read {}: {error}", path.display());
        });
        let relative_path = relative_path(&repo_root, &path);

        for source_line in production_lines(&source) {
            if is_comment_only_line(&source_line.text) {
                continue;
            }
            if source_line.text.contains(rule.pattern) {
                debts.push(TemporaryDebt {
                    path: relative_path.clone(),
                    line: source_line.number,
                    pattern: rule.pattern,
                    text: source_line.text.trim().to_string(),
                    reason: rule.reason,
                });
            }
        }
    }

    debts
}

fn collect_public_fields_in_struct(
    path_suffix: &'static str,
    struct_name: &'static str,
    reason: &'static str,
) -> Vec<TemporaryDebt> {
    let repo_root = repo_root();
    let path = repo_root.join(path_suffix);
    let source = fs::read_to_string(&path).unwrap_or_else(|error| {
        panic!("failed to read {}: {error}", path.display());
    });
    let relative_path = relative_path(&repo_root, &path);
    let mut debts = Vec::new();
    let mut inside_struct = false;
    let mut brace_depth = 0isize;
    let struct_marker = format!("struct {struct_name}");

    for source_line in production_lines(&source) {
        if is_comment_only_line(&source_line.text) {
            continue;
        }

        let trimmed = source_line.text.trim();
        if !inside_struct {
            if trimmed.contains(&struct_marker) {
                inside_struct = true;
                brace_depth = brace_delta(&source_line.text);
            }
            continue;
        }

        if (trimmed.starts_with("pub ") || trimmed.starts_with("pub(")) && trimmed.contains(':') {
            debts.push(TemporaryDebt {
                path: relative_path.clone(),
                line: source_line.number,
                pattern: "pub... <field>:",
                text: trimmed.to_string(),
                reason,
            });
        }

        brace_depth += brace_delta(&source_line.text);
        if brace_depth <= 0 {
            break;
        }
    }

    debts
}

fn named_struct_fields<'a>(syntax: &'a syn::File, struct_name: &str) -> Vec<&'a syn::Field> {
    let item = syntax
        .items
        .iter()
        .find_map(|item| match item {
            syn::Item::Struct(item) if item.ident == struct_name => Some(item),
            _ => None,
        })
        .unwrap_or_else(|| panic!("source should define named struct {struct_name}"));
    let syn::Fields::Named(fields) = &item.fields else {
        panic!("{struct_name} should use named fields");
    };
    fields.named.iter().collect()
}

fn inherent_impl_methods<'a>(
    syntax: &'a syn::File,
    type_name: &str,
    method_name: &str,
) -> Vec<&'a syn::ImplItemFn> {
    syntax
        .items
        .iter()
        .filter_map(|item| match item {
            syn::Item::Impl(item)
                if item.trait_.is_none()
                    && !attributes_are_test_only(&item.attrs)
                    && type_is_simple_path(item.self_ty.as_ref(), &[type_name]) =>
            {
                Some(item)
            }
            _ => None,
        })
        .flat_map(|item| item.items.iter())
        .filter_map(|item| match item {
            syn::ImplItem::Fn(method)
                if method.sig.ident == method_name && !attributes_are_test_only(&method.attrs) =>
            {
                Some(method)
            }
            _ => None,
        })
        .collect()
}

fn top_level_function<'a>(syntax: &'a syn::File, function_name: &str) -> &'a syn::ItemFn {
    syntax
        .items
        .iter()
        .find_map(|item| match item {
            syn::Item::Fn(function)
                if !attributes_are_test_only(&function.attrs)
                    && function.sig.ident == function_name =>
            {
                Some(function)
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("expected one non-test function named {function_name}"))
}

fn is_named_path_type(ty: &syn::Type, expected_name: &str) -> bool {
    matches!(
        ty,
        syn::Type::Path(type_path)
            if type_path.qself.is_none()
                && type_path.path.segments.last().is_some_and(|segment| {
                    segment.ident == expected_name
                        && matches!(segment.arguments, syn::PathArguments::None)
                })
    )
}

fn type_mentions_named_path(ty: &syn::Type, expected_name: &str) -> bool {
    struct NamedTypeVisitor<'a> {
        expected_name: &'a str,
        found: bool,
    }

    impl<'ast> Visit<'ast> for NamedTypeVisitor<'_> {
        fn visit_type_path(&mut self, type_path: &'ast syn::TypePath) {
            if type_path
                .path
                .segments
                .iter()
                .any(|segment| segment.ident == self.expected_name)
            {
                self.found = true;
                return;
            }
            visit::visit_type_path(self, type_path);
        }
    }

    let mut visitor = NamedTypeVisitor {
        expected_name,
        found: false,
    };
    visitor.visit_type(ty);
    visitor.found
}

fn is_single_generic_named_type(ty: &syn::Type, outer_name: &str, inner_name: &str) -> bool {
    let syn::Type::Path(outer) = ty else {
        return false;
    };
    let Some(outer_segment) = outer.path.segments.last() else {
        return false;
    };
    if outer.qself.is_some() || outer_segment.ident != outer_name {
        return false;
    }
    let syn::PathArguments::AngleBracketed(arguments) = &outer_segment.arguments else {
        return false;
    };
    let Some(syn::GenericArgument::Type(inner)) = arguments.args.first() else {
        return false;
    };
    arguments.args.len() == 1 && is_named_path_type(inner, inner_name)
}

fn format_violations(violations: &[BoundaryViolation]) -> String {
    violations
        .iter()
        .map(|violation| {
            format!(
                "{}:{}: {} matched `{}` in rule `{}`",
                violation.path, violation.line, violation.text, violation.pattern, violation.rule
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn format_temporary_debts(debts: &[TemporaryDebt]) -> String {
    debts
        .iter()
        .map(|debt| {
            format!(
                "{}:{}: {} matched `{}`; reason: {}",
                debt.path, debt.line, debt.text, debt.pattern, debt.reason
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn production_lines(source: &str) -> Vec<SourceLine> {
    production_lines_in_syntax(source, &parse_architecture_source(source))
}

fn production_lines_in_syntax(source: &str, syntax: &syn::File) -> Vec<SourceLine> {
    let code_only_source = rust_code_without_comments_and_literals(source);
    let mut visitor = TestOnlyItemRangeVisitor::default();
    visitor.visit_file(syntax);

    code_only_source
        .lines()
        .enumerate()
        .filter_map(|(index, line)| {
            let number = index + 1;
            (!visitor
                .ranges
                .iter()
                .any(|(start, end)| (*start..=*end).contains(&number)))
            .then(|| SourceLine {
                number,
                text: line.to_string(),
            })
        })
        .collect()
}

fn assert_no_production_callable_reference_named_in_paths(
    message: &str,
    roots: &[&str],
    callable_name: &str,
) {
    let mut violations = Vec::new();
    for root in roots {
        for path in rust_files_under(&repo_root().join(root)) {
            if is_test_only_path(&path) {
                continue;
            }
            let source = fs::read_to_string(&path)
                .unwrap_or_else(|error| panic!("failed to read {}: {error}", path.display()));
            for line in production_callable_reference_lines(&source, callable_name) {
                violations.push(format!("{}:{line}", path.display()));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "{message}\n{}",
        violations.join("\n")
    );
}

fn production_callable_reference_lines(source: &str, callable_name: &str) -> Vec<usize> {
    let syntax = syn::parse_file(source)
        .unwrap_or_else(|error| panic!("architecture source must parse as Rust: {error}"));
    let mut visitor = ProductionCallableReferenceVisitor {
        callable_name,
        lines: Vec::new(),
    };
    visitor.visit_file(&syntax);
    visitor.lines.sort_unstable();
    visitor.lines.dedup();
    visitor.lines
}

struct ProductionCallableReferenceVisitor<'a> {
    callable_name: &'a str,
    lines: Vec<usize>,
}

impl<'ast> Visit<'ast> for ProductionCallableReferenceVisitor<'_> {
    fn visit_item(&mut self, item: &'ast syn::Item) {
        if item_attributes(item).is_some_and(attributes_are_test_only) {
            return;
        }
        visit::visit_item(self, item);
    }

    fn visit_impl_item(&mut self, item: &'ast syn::ImplItem) {
        if impl_item_attributes(item).is_some_and(attributes_are_test_only) {
            return;
        }
        visit::visit_impl_item(self, item);
    }

    fn visit_trait_item(&mut self, item: &'ast syn::TraitItem) {
        if trait_item_attributes(item).is_some_and(attributes_are_test_only) {
            return;
        }
        visit::visit_trait_item(self, item);
    }

    fn visit_foreign_item(&mut self, item: &'ast syn::ForeignItem) {
        if foreign_item_attributes(item).is_some_and(attributes_are_test_only) {
            return;
        }
        visit::visit_foreign_item(self, item);
    }

    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        if call.method == self.callable_name {
            self.lines.push(call.method.span().start().line);
        }
        visit::visit_expr_method_call(self, call);
    }

    fn visit_expr_path(&mut self, path: &'ast syn::ExprPath) {
        if path
            .path
            .segments
            .last()
            .is_some_and(|segment| segment.ident == self.callable_name)
        {
            self.lines.push(path.path.span().start().line);
        }
        visit::visit_expr_path(self, path);
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        collect_named_macro_token_lines(&mac.tokens, self.callable_name, &mut self.lines);
        visit::visit_macro(self, mac);
    }
}

fn collect_named_macro_token_lines(
    tokens: &TokenStream,
    callable_name: &str,
    lines: &mut Vec<usize>,
) {
    for token in tokens.clone() {
        match token {
            TokenTree::Ident(identifier) if identifier == callable_name => {
                lines.push(identifier.span().start().line);
            }
            TokenTree::Group(group) => {
                collect_named_macro_token_lines(&group.stream(), callable_name, lines);
            }
            TokenTree::Ident(_) | TokenTree::Punct(_) | TokenTree::Literal(_) => {}
        }
    }
}

const CORE_CONTROLLER_SLICE_CONTRACTS: &[(&str, &str)] = &[
    ("state", "AppState"),
    ("startup", "StartupFeatureReducer"),
    ("session_feature", "SessionFeatureReducer"),
    ("conversation_turn", "ConversationTurnFeatureReducer"),
    ("read_models", "ReadModelFeatureReducer"),
    ("planning", "PlanningFeatureReducer"),
    ("github_review", "GithubReviewFeatureReducer"),
    (
        "conversation_preferences",
        "ConversationPreferenceFeatureReducer",
    ),
];

const CORE_FEATURE_REDUCER_CONTRACTS: &[(&str, &str, &str)] = &[
    (
        "startup_reducer",
        "src/core/app/startup_reducer.rs",
        "StartupFeatureReducer",
    ),
    (
        "session_reducer",
        "src/core/app/session_reducer.rs",
        "SessionFeatureReducer",
    ),
    (
        "conversation_turn_reducer",
        "src/core/app/conversation_turn_reducer.rs",
        "ConversationTurnFeatureReducer",
    ),
    (
        "read_model_reducer",
        "src/core/app/read_model_reducer.rs",
        "ReadModelFeatureReducer",
    ),
    (
        "planning_reducer",
        "src/core/app/planning_reducer.rs",
        "PlanningFeatureReducer",
    ),
    (
        "github_review_reducer",
        "src/core/app/github_review_reducer.rs",
        "GithubReviewFeatureReducer",
    ),
    (
        "conversation_preferences",
        "src/core/app/conversation_preferences.rs",
        "ConversationPreferenceFeatureReducer",
    ),
];

fn core_feature_reducer_sources() -> HashMap<String, String> {
    CORE_FEATURE_REDUCER_CONTRACTS
        .iter()
        .map(|(module_name, path, _)| {
            (
                (*module_name).to_string(),
                fs::read_to_string(path)
                    .unwrap_or_else(|error| panic!("{path} should load: {error}")),
            )
        })
        .collect()
}

fn verify_core_feature_reducer_contract(
    controller_source: &str,
    app_module_source: &str,
    reducer_sources: &HashMap<String, String>,
) -> Result<(), String> {
    let controller_syntax = syn::parse_file(controller_source)
        .map_err(|error| format!("CoreController source must parse as Rust: {error}"))?;
    let controller = controller_syntax
        .items
        .iter()
        .filter_map(|item| match item {
            syn::Item::Struct(item)
                if item.ident == "CoreController" && !attributes_are_test_only(&item.attrs) =>
            {
                Some(item)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    let [controller] = controller.as_slice() else {
        return Err(format!(
            "expected one production CoreController, found {}",
            controller.len()
        ));
    };
    let syn::Fields::Named(controller_fields) = &controller.fields else {
        return Err("CoreController must use named fields".to_string());
    };
    let actual_fields = controller_fields
        .named
        .iter()
        .map(|field| {
            let name = field
                .ident
                .as_ref()
                .ok_or_else(|| "CoreController field must be named".to_string())?
                .to_string();
            let type_name = simple_unqualified_type_name(&field.ty).ok_or_else(|| {
                format!("CoreController.{name} must use one unqualified typed slice")
            })?;
            if !matches!(field.vis, syn::Visibility::Inherited) {
                return Err(format!(
                    "CoreController.{name} must remain a private slice field"
                ));
            }
            Ok((name, type_name))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let expected_fields = CORE_CONTROLLER_SLICE_CONTRACTS
        .iter()
        .map(|(name, type_name)| ((*name).to_string(), (*type_name).to_string()))
        .collect::<Vec<_>>();
    if actual_fields != expected_fields {
        return Err(format!(
            "CoreController must own exactly the eight typed private slices; expected={expected_fields:?}, actual={actual_fields:?}"
        ));
    }

    let app_module_syntax = syn::parse_file(app_module_source)
        .map_err(|error| format!("core app module source must parse as Rust: {error}"))?;
    for &(module_name, _, reducer_type) in CORE_FEATURE_REDUCER_CONTRACTS {
        let declarations = app_module_syntax
            .items
            .iter()
            .filter_map(|item| match item {
                syn::Item::Mod(item) if item.ident == module_name => Some(item),
                _ => None,
            })
            .collect::<Vec<_>>();
        let [declaration] = declarations.as_slice() else {
            return Err(format!(
                "core app must declare exactly one private {module_name} module"
            ));
        };
        if !matches!(declaration.vis, syn::Visibility::Inherited) {
            return Err(format!(
                "mutable reducer module {module_name} must remain private to core/app"
            ));
        }
        for item in &app_module_syntax.items {
            let syn::Item::Use(item_use) = item else {
                continue;
            };
            if matches!(item_use.vis, syn::Visibility::Inherited) {
                continue;
            }
            if use_tree_mentions_identifier(&item_use.tree, reducer_type) {
                return Err(format!(
                    "mutable reducer {reducer_type} must not be publicly re-exported"
                ));
            }
        }

        let source = reducer_sources
            .get(module_name)
            .ok_or_else(|| format!("missing reducer source for {module_name}"))?;
        let syntax = syn::parse_file(source)
            .map_err(|error| format!("{module_name} source must parse as Rust: {error}"))?;
        let reducers = syntax
            .items
            .iter()
            .filter_map(|item| match item {
                syn::Item::Struct(item)
                    if item.ident == reducer_type && !attributes_are_test_only(&item.attrs) =>
                {
                    Some(item)
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        let [reducer] = reducers.as_slice() else {
            return Err(format!(
                "{module_name} must define exactly one production {reducer_type}"
            ));
        };
        let syn::Fields::Named(fields) = &reducer.fields else {
            return Err(format!("{reducer_type} must use named authority fields"));
        };
        if fields.named.is_empty() {
            return Err(format!(
                "{reducer_type} must own at least one typed authority field"
            ));
        }
        for field in &fields.named {
            if !matches!(field.vis, syn::Visibility::Inherited) {
                let field_name = field
                    .ident
                    .as_ref()
                    .map(ToString::to_string)
                    .unwrap_or_else(|| "<unnamed>".to_string());
                return Err(format!(
                    "{reducer_type} authority fields must remain private; found visible {field_name}"
                ));
            }
        }

        let mut references = RustSemanticReferenceVisitor::default();
        references.visit_file(&syntax);
        expand_semantic_alias_paths(&mut references.references.paths, &references.aliases);
        for reference in references.references.paths {
            let identifier = reference.rsplit("::").next().unwrap_or(reference.as_str());
            let cross_reducer = CORE_FEATURE_REDUCER_CONTRACTS
                .iter()
                .any(|(_, _, other_type)| *other_type != reducer_type && *other_type == identifier);
            let forbidden_type = matches!(
                identifier,
                "AppState" | "AppEvent" | "CoreEffect" | "CoreDispatchOutcome"
            );
            let forbidden_layer = crate_reference_matches_prefix(&reference, "crate::adapter")
                || crate_reference_matches_prefix(&reference, "crate::application");
            if forbidden_type || forbidden_layer || cross_reducer {
                return Err(format!(
                    "{reducer_type} has forbidden dependency `{reference}`; reducers must return typed local reductions"
                ));
            }
        }

        for item in &syntax.items {
            let syn::Item::Impl(item_impl) = item else {
                continue;
            };
            if attributes_are_test_only(&item_impl.attrs)
                || !type_path_ends_with_ident(item_impl.self_ty.as_ref(), reducer_type)
            {
                continue;
            }
            if item_impl.trait_.as_ref().is_some_and(|(_, path, _)| {
                path.segments
                    .last()
                    .is_some_and(|segment| segment.ident == "Deref" || segment.ident == "DerefMut")
            }) {
                return Err(format!(
                    "{reducer_type} must not expose raw authority through Deref/DerefMut"
                ));
            }
            for item in &item_impl.items {
                let syn::ImplItem::Fn(method) = item else {
                    continue;
                };
                if attributes_are_test_only(&method.attrs) {
                    continue;
                }
                if return_type_contains_mutable_reference(&method.sig.output) {
                    return Err(format!(
                        "{reducer_type}::{} must not return mutable raw authority",
                        method.sig.ident
                    ));
                }
            }
        }
    }
    Ok(())
}

fn simple_unqualified_type_name(ty: &syn::Type) -> Option<String> {
    let syn::Type::Path(type_path) = ty else {
        return None;
    };
    if type_path.qself.is_some()
        || type_path.path.leading_colon.is_some()
        || type_path.path.segments.len() != 1
        || !matches!(
            type_path.path.segments[0].arguments,
            syn::PathArguments::None
        )
    {
        return None;
    }
    Some(type_path.path.segments[0].ident.to_string())
}

fn first_named_struct_field_name(source: &str, struct_name: &str) -> Option<String> {
    let syntax = syn::parse_file(source).ok()?;
    let item = syntax.items.iter().find_map(|item| match item {
        syn::Item::Struct(item) if item.ident == struct_name => Some(item),
        _ => None,
    })?;
    let syn::Fields::Named(fields) = &item.fields else {
        return None;
    };
    fields
        .named
        .first()?
        .ident
        .as_ref()
        .map(ToString::to_string)
}

fn use_tree_mentions_identifier(tree: &syn::UseTree, expected: &str) -> bool {
    match tree {
        syn::UseTree::Path(path) => {
            path.ident == expected || use_tree_mentions_identifier(&path.tree, expected)
        }
        syn::UseTree::Name(name) => name.ident == expected,
        syn::UseTree::Rename(rename) => rename.ident == expected || rename.rename == expected,
        syn::UseTree::Group(group) => group
            .items
            .iter()
            .any(|tree| use_tree_mentions_identifier(tree, expected)),
        syn::UseTree::Glob(_) => false,
    }
}

fn use_tree_is_simple_path(tree: &syn::UseTree, expected: &[&str]) -> bool {
    let Some((head, tail)) = expected.split_first() else {
        return false;
    };
    match tree {
        syn::UseTree::Path(path) => {
            path.ident == *head && use_tree_is_simple_path(&path.tree, tail)
        }
        syn::UseTree::Name(name) => tail.is_empty() && name.ident == *head,
        _ => false,
    }
}

fn type_path_ends_with_ident(ty: &syn::Type, expected: &str) -> bool {
    matches!(
        ty,
        syn::Type::Path(type_path)
            if type_path.qself.is_none()
                && type_path
                    .path
                    .segments
                    .last()
                    .is_some_and(|segment| segment.ident == expected)
    )
}

fn type_is_single_generic_path(ty: &syn::Type, outer: &str, inner: &str) -> bool {
    let syn::Type::Path(type_path) = ty else {
        return false;
    };
    if type_path.qself.is_some()
        || type_path.path.leading_colon.is_some()
        || type_path.path.segments.len() != 1
    {
        return false;
    }
    let segment = &type_path.path.segments[0];
    if segment.ident != outer {
        return false;
    }
    let syn::PathArguments::AngleBracketed(arguments) = &segment.arguments else {
        return false;
    };
    matches!(
        arguments.args.iter().collect::<Vec<_>>().as_slice(),
        [syn::GenericArgument::Type(argument)] if type_is_simple_path(argument, &[inner])
    )
}

fn return_type_contains_mutable_reference(output: &syn::ReturnType) -> bool {
    struct MutableReferenceVisitor {
        found: bool,
    }
    impl<'ast> Visit<'ast> for MutableReferenceVisitor {
        fn visit_type_reference(&mut self, reference: &'ast syn::TypeReference) {
            if reference.mutability.is_some() {
                self.found = true;
                return;
            }
            visit::visit_type_reference(self, reference);
        }
    }
    let syn::ReturnType::Type(_, ty) = output else {
        return false;
    };
    let mut visitor = MutableReferenceVisitor { found: false };
    visitor.visit_type(ty);
    visitor.found
}

fn verify_turn_stream_authority_match_contract(
    update_source: &str,
    reducer_source: &str,
) -> Result<(), String> {
    let update_syntax = syn::parse_file(update_source)
        .map_err(|error| format!("TurnStreamUpdate source must parse as Rust: {error}"))?;
    let reducer_syntax = syn::parse_file(reducer_source)
        .map_err(|error| format!("conversation/turn reducer source must parse as Rust: {error}"))?;
    let update_enums = update_syntax
        .items
        .iter()
        .filter_map(|item| match item {
            syn::Item::Enum(item)
                if item.ident == "TurnStreamUpdate" && !attributes_are_test_only(&item.attrs) =>
            {
                Some(item)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    let [updates] = update_enums.as_slice() else {
        return Err(format!(
            "expected one production TurnStreamUpdate enum, found {}",
            update_enums.len()
        ));
    };
    let expected = updates
        .variants
        .iter()
        .map(|variant| variant.ident.to_string())
        .collect::<HashSet<_>>();

    // plan 18 K2-3, Q5-2: the reducer finds the owning session; the method of that session holds
    // the authority transition.
    let methods =
        inherent_impl_methods(&reducer_syntax, "ThreadSession", "apply_turn_stream_event");
    let [method] = methods.as_slice() else {
        return Err(format!(
            "expected one ThreadSession::apply_turn_stream_event, found {}",
            methods.len()
        ));
    };
    let authority_matches = method
        .block
        .stmts
        .iter()
        .filter_map(|statement| match statement {
            syn::Stmt::Expr(syn::Expr::Match(expression), None)
                if expression_is_shared_stream_update(&expression.expr) =>
            {
                Some(expression)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    let [authority_match] = authority_matches.as_slice() else {
        return Err(format!(
            "expected one direct `match &stream_snapshot.update` authority transition, found {}",
            authority_matches.len()
        ));
    };
    let mut actual = HashSet::new();
    for arm in &authority_match.arms {
        if arm.guard.is_some() {
            return Err(format!(
                "TurnStreamUpdate authority arm at line {} must not use a match guard",
                arm.span().start().line
            ));
        }
        for variant in exact_enum_pattern_variants(&arm.pat, "TurnStreamUpdate")? {
            if !actual.insert(variant.clone()) {
                return Err(format!(
                    "TurnStreamUpdate::{variant} must appear in exactly one authority arm"
                ));
            }
        }
    }
    if actual != expected {
        return Err(format!(
            "TurnStreamUpdate authority match must exactly cover the enum ({})",
            core_effect_set_difference(&actual, &expected)
        ));
    }
    Ok(())
}

fn expression_is_shared_stream_update(expression: &syn::Expr) -> bool {
    matches!(
        expression,
        syn::Expr::Reference(reference)
            if reference.mutability.is_none()
                && expression_is_field_path(
                    reference.expr.as_ref(),
                    "stream_snapshot",
                    "update",
                )
    )
}

fn exact_enum_pattern_variants(pattern: &syn::Pat, enum_name: &str) -> Result<Vec<String>, String> {
    match pattern {
        syn::Pat::Or(pattern) => {
            let mut variants = Vec::new();
            for case in &pattern.cases {
                variants.extend(exact_enum_pattern_variants(case, enum_name)?);
            }
            Ok(variants)
        }
        syn::Pat::Wild(_) => Err("wildcard patterns are forbidden".to_string()),
        syn::Pat::Struct(pattern) => {
            exact_two_segment_enum_variant(&pattern.path, enum_name).map(|variant| vec![variant])
        }
        syn::Pat::TupleStruct(pattern) => {
            exact_two_segment_enum_variant(&pattern.path, enum_name).map(|variant| vec![variant])
        }
        syn::Pat::Path(pattern) if pattern.qself.is_none() => {
            exact_two_segment_enum_variant(&pattern.path, enum_name).map(|variant| vec![variant])
        }
        _ => Err(format!(
            "{enum_name} authority arms may only use exact variant or or-patterns"
        )),
    }
}

fn exact_two_segment_enum_variant(path: &syn::Path, enum_name: &str) -> Result<String, String> {
    if path.leading_colon.is_some() || path.segments.len() != 2 {
        return Err(format!(
            "pattern path must be exactly {enum_name}::<Variant>"
        ));
    }
    let mut segments = path.segments.iter();
    let owner = segments.next().expect("path length checked");
    let variant = segments.next().expect("path length checked");
    if owner.ident != enum_name
        || !matches!(owner.arguments, syn::PathArguments::None)
        || !matches!(variant.arguments, syn::PathArguments::None)
    {
        return Err(format!(
            "pattern path must be exactly {enum_name}::<Variant>"
        ));
    }
    Ok(variant.ident.to_string())
}

fn macro_token_identifiers(tokens: &proc_macro2::TokenStream) -> HashSet<String> {
    fn collect(tokens: proc_macro2::TokenStream, identifiers: &mut HashSet<String>) {
        for token in tokens {
            match token {
                proc_macro2::TokenTree::Group(group) => collect(group.stream(), identifiers),
                proc_macro2::TokenTree::Ident(ident) => {
                    identifiers.insert(ident.to_string());
                }
                proc_macro2::TokenTree::Literal(_) | proc_macro2::TokenTree::Punct(_) => {}
            }
        }
    }

    let mut identifiers = HashSet::new();
    collect(tokens.clone(), &mut identifiers);
    identifiers
}

const PARALLEL_CONTROL_PLANE_EFFECT_CONTRACTS: &[(&str, &str)] = &[
    ("EnterParallelMode", "spawn_entry"),
    ("RefreshSupervisor", "spawn_supervisor_snapshot_refresh"),
    ("InspectSupervisor", "spawn_supervisor_inspection"),
    ("RunOrchestrator", "spawn_orchestrator_wake"),
    ("RunOrchestratorTick", "spawn_orchestrator_tick"),
    (
        "PollPendingDispatchWake",
        "spawn_pending_dispatch_wake_poll",
    ),
    ("MutateDispatchCommands", "spawn_dispatch_command_mutation"),
];

fn verify_parallel_control_plane_effect_totality_contract(
    effect_source: &str,
    controller_source: &str,
    runner_source: &str,
) -> Result<(), String> {
    let effect_syntax = syn::parse_file(effect_source)
        .map_err(|error| format!("parallel effect source must parse as Rust: {error}"))?;
    let controller_syntax = syn::parse_file(controller_source)
        .map_err(|error| format!("parallel controller source must parse as Rust: {error}"))?;
    let runner_syntax = syn::parse_file(runner_source)
        .map_err(|error| format!("parallel effect runner source must parse as Rust: {error}"))?;

    let effect_enums = effect_syntax
        .items
        .iter()
        .filter_map(|item| match item {
            syn::Item::Enum(item)
                if item.ident == "ParallelModeControlPlaneEffect"
                    && !attributes_are_test_only(&item.attrs) =>
            {
                Some(item)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    let [effect_enum] = effect_enums.as_slice() else {
        return Err(format!(
            "expected one production ParallelModeControlPlaneEffect enum, found {}",
            effect_enums.len()
        ));
    };
    let enum_variants = effect_enum
        .variants
        .iter()
        .map(|variant| variant.ident.to_string())
        .collect::<HashSet<_>>();
    let expected_variants = PARALLEL_CONTROL_PLANE_EFFECT_CONTRACTS
        .iter()
        .map(|(variant, _)| (*variant).to_string())
        .collect::<HashSet<_>>();
    if enum_variants != expected_variants {
        return Err(format!(
            "parallel effect enum variants must exactly match audited totality contracts ({})",
            core_effect_set_difference(&enum_variants, &expected_variants)
        ));
    }

    let run_effect = find_inherent_method_ending_type(
        &controller_syntax,
        "ParallelModeControlPlaneController",
        "run_effect",
    )?;
    let dispatch = match run_effect.block.stmts.as_slice() {
        [syn::Stmt::Expr(syn::Expr::Match(dispatch), None)]
            if expression_is_simple_path(dispatch.expr.as_ref(), &["effect"]) =>
        {
            dispatch
        }
        _ => {
            return Err(
                "parallel controller run_effect must be exactly one `match effect` expression"
                    .to_string(),
            );
        }
    };
    let contracts = PARALLEL_CONTROL_PLANE_EFFECT_CONTRACTS
        .iter()
        .copied()
        .collect::<HashMap<_, _>>();
    let mut arms = HashMap::new();
    for arm in &dispatch.arms {
        if arm.guard.is_some() {
            return Err(format!(
                "parallel effect dispatch arm at line {} must not use a match guard",
                arm.span().start().line
            ));
        }
        let variant = exact_parallel_effect_pattern_variant(&arm.pat)?;
        if arms.insert(variant.clone(), arm).is_some() {
            return Err(format!(
                "ParallelModeControlPlaneEffect::{variant} must have exactly one dispatch arm"
            ));
        }
    }
    if arms.keys().cloned().collect::<HashSet<_>>() != enum_variants {
        return Err(format!(
            "parallel effect dispatch arms must exactly match the enum ({})",
            core_effect_set_difference(
                &arms.keys().cloned().collect::<HashSet<_>>(),
                &enum_variants,
            )
        ));
    }
    for (variant, arm) in arms {
        let launcher = contracts
            .get(variant.as_str())
            .ok_or_else(|| format!("missing parallel effect contract for {variant}"))?;
        let syn::Expr::Block(body) = arm.body.as_ref() else {
            return Err(format!(
                "ParallelModeControlPlaneEffect::{variant} dispatch must use an explicit block"
            ));
        };
        verify_parallel_effect_dispatch_arm(&variant, &body.block, launcher)?;
    }

    verify_parallel_panic_total_sink(&runner_syntax)?;
    for &(_, launcher) in PARALLEL_CONTROL_PLANE_EFFECT_CONTRACTS {
        let method = find_inherent_method_ending_type(
            &runner_syntax,
            "ParallelModeControlPlaneEffectRunner",
            launcher,
        )?;
        verify_parallel_effect_launcher(method, launcher)?;
    }
    Ok(())
}

fn find_inherent_method_ending_type<'a>(
    syntax: &'a syn::File,
    type_name: &str,
    method_name: &str,
) -> Result<&'a syn::ImplItemFn, String> {
    let methods = syntax
        .items
        .iter()
        .filter_map(|item| match item {
            syn::Item::Impl(item)
                if item.trait_.is_none()
                    && !attributes_are_test_only(&item.attrs)
                    && type_path_ends_with_ident(item.self_ty.as_ref(), type_name) =>
            {
                Some(item)
            }
            _ => None,
        })
        .flat_map(|item| item.items.iter())
        .filter_map(|item| match item {
            syn::ImplItem::Fn(method)
                if method.sig.ident == method_name && !attributes_are_test_only(&method.attrs) =>
            {
                Some(method)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    if methods.len() != 1 {
        return Err(format!(
            "expected one production {type_name}::{method_name}, found {}",
            methods.len()
        ));
    }
    Ok(methods[0])
}

fn exact_parallel_effect_pattern_variant(pattern: &syn::Pat) -> Result<String, String> {
    match pattern {
        syn::Pat::Or(_) => Err("or-patterns are forbidden in parallel effect dispatch".to_string()),
        syn::Pat::Wild(_) => {
            Err("wildcard patterns are forbidden in parallel effect dispatch".to_string())
        }
        syn::Pat::Struct(pattern) => {
            exact_two_segment_enum_variant(&pattern.path, "ParallelModeControlPlaneEffect")
        }
        syn::Pat::TupleStruct(pattern) => {
            exact_two_segment_enum_variant(&pattern.path, "ParallelModeControlPlaneEffect")
        }
        syn::Pat::Path(pattern) if pattern.qself.is_none() => {
            exact_two_segment_enum_variant(&pattern.path, "ParallelModeControlPlaneEffect")
        }
        _ => Err(
            "parallel effect dispatch must use one exact ParallelModeControlPlaneEffect variant"
                .to_string(),
        ),
    }
}

fn verify_parallel_effect_dispatch_arm(
    variant: &str,
    body: &syn::Block,
    launcher: &str,
) -> Result<(), String> {
    let top_level_launchers = body
        .stmts
        .iter()
        .filter_map(direct_parallel_effect_runner_launcher)
        .collect::<Vec<_>>();
    if top_level_launchers.as_slice() != [launcher] {
        return Err(format!(
            "ParallelModeControlPlaneEffect::{variant} must map to one unconditional top-level self.effect_runner.{launcher}(...); found {top_level_launchers:?}"
        ));
    }
    let mut audit = ParallelEffectDispatchVisitor::default();
    audit.visit_block(body);
    if audit.launchers.as_slice() != [launcher] {
        return Err(format!(
            "ParallelModeControlPlaneEffect::{variant} must not launch through a bypass; found {:?}",
            audit.launchers
        ));
    }
    if audit.try_count != 0 {
        return Err(format!(
            "ParallelModeControlPlaneEffect::{variant} must not use ? before completion"
        ));
    }
    if variant == "RefreshSupervisor" {
        if audit.returns != 1 || !refresh_arm_has_exact_sync_settlement(body) {
            return Err(
                "RefreshSupervisor's no-snapshot path must use one explicit synchronous settlement"
                    .to_string(),
            );
        }
    } else if audit.returns != 0 {
        return Err(format!(
            "ParallelModeControlPlaneEffect::{variant} must not return before its panic-total worker"
        ));
    }
    Ok(())
}

fn direct_parallel_effect_runner_launcher(statement: &syn::Stmt) -> Option<String> {
    let syn::Stmt::Expr(syn::Expr::MethodCall(call), Some(_)) = statement else {
        return None;
    };
    if !expression_is_self_field(call.receiver.as_ref(), "effect_runner")
        || !call.method.to_string().starts_with("spawn_")
    {
        return None;
    }
    Some(call.method.to_string())
}

#[derive(Default)]
struct ParallelEffectDispatchVisitor {
    launchers: Vec<String>,
    returns: usize,
    try_count: usize,
}

impl<'ast> Visit<'ast> for ParallelEffectDispatchVisitor {
    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        if expression_is_self_field(call.receiver.as_ref(), "effect_runner")
            && call.method.to_string().starts_with("spawn_")
        {
            self.launchers.push(call.method.to_string());
        }
        visit::visit_expr_method_call(self, call);
    }

    fn visit_expr_return(&mut self, expression: &'ast syn::ExprReturn) {
        self.returns += 1;
        visit::visit_expr_return(self, expression);
    }

    fn visit_expr_try(&mut self, expression: &'ast syn::ExprTry) {
        self.try_count += 1;
        visit::visit_expr_try(self, expression);
    }
}

fn refresh_arm_has_exact_sync_settlement(body: &syn::Block) -> bool {
    let mut visitor = RefreshSyncSettlementVisitor::default();
    visitor.visit_block(body);
    visitor.completion_commands == 1
        && visitor.runtime_handle_calls == 1
        && visitor.drain_outcome_returns == 1
}

#[derive(Default)]
struct RefreshSyncSettlementVisitor {
    completion_commands: usize,
    runtime_handle_calls: usize,
    drain_outcome_returns: usize,
}

impl<'ast> Visit<'ast> for RefreshSyncSettlementVisitor {
    fn visit_expr_struct(&mut self, expression: &'ast syn::ExprStruct) {
        if path_is_simple(
            &expression.path,
            &[
                "ParallelModeControlPlaneCommand",
                "SupervisorSnapshotRefreshCompleted",
            ],
        ) {
            self.completion_commands += 1;
        }
        visit::visit_expr_struct(self, expression);
    }

    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        if call.method == "handle"
            && matches!(
                call.receiver.as_ref(),
                syn::Expr::Field(runtime)
                    if expression_is_simple_path(runtime.base.as_ref(), &["self"])
                        && matches!(
                            &runtime.member,
                            syn::Member::Named(member) if member == "runtime"
                        )
            )
        {
            self.runtime_handle_calls += 1;
        }
        visit::visit_expr_method_call(self, call);
    }

    fn visit_expr_return(&mut self, expression: &'ast syn::ExprReturn) {
        if matches!(
            expression.expr.as_deref(),
            Some(syn::Expr::MethodCall(call))
                if call.method == "drain_outcome"
                    && expression_is_simple_path(call.receiver.as_ref(), &["self"])
                    && matches!(
                        call.args.iter().collect::<Vec<_>>().as_slice(),
                        [argument] if expression_is_simple_path(argument, &["outcome"])
                    )
        ) {
            self.drain_outcome_returns += 1;
        }
        visit::visit_expr_return(self, expression);
    }
}

fn verify_parallel_panic_total_sink(runner_syntax: &syn::File) -> Result<(), String> {
    let sink = find_production_function(runner_syntax, "spawn_parallel_effect_completion_worker")?;
    let mut visitor = ParallelPanicSinkVisitor::default();
    visitor.visit_block(&sink.block);
    if visitor.thread_spawns != 1
        || visitor.redacted_catches != 2
        || visitor.unwrap_or_calls != 1
        || visitor.completion_sends != 1
        || visitor.returns != 0
        || visitor.try_count != 0
    {
        return Err(format!(
            "shared parallel panic-total sink must catch work and publication exactly once; spawn={}, catch={}, fallback={}, send={}, return={}, ?={}",
            visitor.thread_spawns,
            visitor.redacted_catches,
            visitor.unwrap_or_calls,
            visitor.completion_sends,
            visitor.returns,
            visitor.try_count,
        ));
    }
    Ok(())
}

#[derive(Default)]
struct ParallelPanicSinkVisitor {
    thread_spawns: usize,
    redacted_catches: usize,
    unwrap_or_calls: usize,
    completion_sends: usize,
    returns: usize,
    try_count: usize,
}

impl<'ast> Visit<'ast> for ParallelPanicSinkVisitor {
    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        if expression_is_simple_path(call.func.as_ref(), &["thread", "spawn"]) {
            self.thread_spawns += 1;
        }
        if expression_is_simple_path(call.func.as_ref(), &["catch_redacted_worker_unwind"]) {
            self.redacted_catches += 1;
        }
        visit::visit_expr_call(self, call);
    }

    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        if call.method == "unwrap_or" {
            self.unwrap_or_calls += 1;
        }
        if call.method == "send_control_plane_event" {
            self.completion_sends += 1;
        }
        visit::visit_expr_method_call(self, call);
    }

    fn visit_expr_return(&mut self, expression: &'ast syn::ExprReturn) {
        self.returns += 1;
        visit::visit_expr_return(self, expression);
    }

    fn visit_expr_try(&mut self, expression: &'ast syn::ExprTry) {
        self.try_count += 1;
        visit::visit_expr_try(self, expression);
    }
}

fn verify_parallel_effect_launcher(method: &syn::ImplItemFn, launcher: &str) -> Result<(), String> {
    if !matches!(method.sig.output, syn::ReturnType::Default) {
        return Err(format!("{launcher} must return unit"));
    }
    let direct_sinks = method
        .block
        .stmts
        .iter()
        .filter(|statement| {
            matches!(
                statement,
                syn::Stmt::Expr(syn::Expr::Call(call), Some(_))
                    if expression_is_simple_path(
                        call.func.as_ref(),
                        &["spawn_parallel_effect_completion_worker"],
                    )
                        && matches!(
                            call.args.iter().collect::<Vec<_>>().as_slice(),
                            [_, panic_completion, syn::Expr::Closure(_)]
                                if expression_is_simple_path(
                                    panic_completion,
                                    &["panic_completion"],
                                )
                        )
            )
        })
        .count();
    if direct_sinks != 1
        || !method.block.stmts.last().is_some_and(|statement| {
            matches!(
                statement,
                syn::Stmt::Expr(syn::Expr::Call(call), Some(_))
                    if expression_is_simple_path(
                        call.func.as_ref(),
                        &["spawn_parallel_effect_completion_worker"],
                    )
            )
        })
    {
        return Err(format!(
            "{launcher} must end in one unconditional shared panic-total completion sink"
        ));
    }
    let mut bypass = ParallelLauncherOuterVisitor::default();
    bypass.visit_block(&method.block);
    if bypass.shared_sinks != 1
        || bypass.returns != 0
        || bypass.try_count != 0
        || bypass.forbidden_calls != 0
    {
        return Err(format!(
            "{launcher} must reach the shared panic-total completion sink without synchronous work or bypass (sink={}, return={}, ?={}, forbidden_calls={})",
            bypass.shared_sinks, bypass.returns, bypass.try_count, bypass.forbidden_calls
        ));
    }
    Ok(())
}

#[derive(Default)]
struct ParallelLauncherOuterVisitor {
    shared_sinks: usize,
    returns: usize,
    try_count: usize,
    forbidden_calls: usize,
}

impl<'ast> Visit<'ast> for ParallelLauncherOuterVisitor {
    fn visit_expr_closure(&mut self, _expression: &'ast syn::ExprClosure) {}

    fn visit_expr_async(&mut self, _expression: &'ast syn::ExprAsync) {}

    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        if expression_is_simple_path(
            call.func.as_ref(),
            &["spawn_parallel_effect_completion_worker"],
        ) {
            self.shared_sinks += 1;
        } else if !expression_is_simple_path(call.func.as_ref(), &["effect_failed"])
            && !expression_is_simple_path(call.func.as_ref(), &["Err"])
        {
            self.forbidden_calls += 1;
        }
        visit::visit_expr_call(self, call);
    }

    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        if call.method != "clone" && call.method != "to_string" {
            self.forbidden_calls += 1;
        }
        visit::visit_expr_method_call(self, call);
    }

    fn visit_expr_return(&mut self, expression: &'ast syn::ExprReturn) {
        self.returns += 1;
        visit::visit_expr_return(self, expression);
    }

    fn visit_expr_try(&mut self, expression: &'ast syn::ExprTry) {
        self.try_count += 1;
        visit::visit_expr_try(self, expression);
    }
}

const CORE_EFFECT_LAUNCH_CONTRACTS: &[(&str, &str, &str)] = &[
    (
        "RunStartupChecks",
        "spawn_startup_checks",
        "spawn_effect_completion_worker",
    ),
    (
        "LoadSessionCatalog",
        "spawn_session_catalog_load",
        "spawn_effect_completion_worker",
    ),
    (
        "RenameSession",
        "spawn_session_rename",
        "spawn_effect_completion_worker",
    ),
    (
        "LoadConversation",
        "spawn_conversation_load",
        "spawn_effect_completion_worker",
    ),
    (
        "LoadParallelPeekConversation",
        "spawn_parallel_peek_conversation_load",
        "spawn_effect_completion_worker",
    ),
    (
        "LoadReviewCenter",
        "spawn_review_center_load",
        "spawn_effect_completion_worker",
    ),
    (
        "LoadQueueAuthority",
        "spawn_queue_authority_load",
        "spawn_effect_completion_worker",
    ),
    (
        "LoadDirectionsMaintenance",
        "spawn_directions_maintenance_load",
        "spawn_effect_completion_worker",
    ),
    (
        "LoadPlanningRuntime",
        "spawn_planning_runtime_projection_load",
        "spawn_effect_completion_worker",
    ),
    (
        "ResetPlanningWorkspace",
        "spawn_planning_workspace_reset",
        "spawn_effect_completion_worker",
    ),
    (
        "StageSimplePlanningDraft",
        "spawn_simple_planning_draft_stage",
        "spawn_effect_completion_worker",
    ),
    (
        "StagePlanningEditor",
        "spawn_planning_editor_stage",
        "spawn_effect_completion_worker",
    ),
    (
        "MutatePlanningEditor",
        "spawn_planning_editor_mutation",
        "spawn_effect_completion_worker",
    ),
    (
        "LoadSimplePlanningEditor",
        "spawn_simple_planning_editor_load",
        "spawn_effect_completion_worker",
    ),
    (
        "PromoteSimplePlanningDraft",
        "spawn_simple_planning_draft_promotion",
        "spawn_effect_completion_worker",
    ),
    (
        "ExecuteQueueMutation",
        "spawn_queue_mutation",
        "spawn_effect_completion_worker",
    ),
    (
        "SetupGithubReviewPolling",
        "spawn_github_review_polling_setup",
        "spawn_effect_completion_worker_with_recovery",
    ),
    (
        "PollGithubReview",
        "spawn_github_review_poll",
        "spawn_effect_completion_worker",
    ),
    (
        "PrepareManualPrompt",
        "spawn_manual_prompt_preparation",
        "spawn_effect_completion_worker_with_recovery",
    ),
    (
        "SubmitApprovalDecision",
        "spawn_approval_decision_submission",
        "spawn_effect_completion_worker",
    ),
    (
        "PersistApprovalReview",
        "spawn_approval_review_persistence",
        "spawn_effect_completion_worker",
    ),
    (
        "PersistConversationPreferences",
        "spawn_conversation_preference_persistence",
        "spawn_effect_completion_worker",
    ),
    (
        "SubmitTurn",
        "spawn_turn_submission",
        "core_turn_submission::spawn_turn_submission_worker",
    ),
    (
        "RequestStopAllSessions",
        "spawn_stop_request_attempt",
        "spawn_effect_completion_worker_with_recovery",
    ),
    (
        "InterruptTurn",
        "spawn_turn_interrupt_attempt",
        "spawn_effect_completion_worker_with_recovery",
    ),
    (
        "SteerTurn",
        "spawn_turn_steer",
        "spawn_effect_completion_worker",
    ),
    (
        "EvaluatePostTurn",
        "spawn_post_turn_evaluation",
        "spawn_effect_completion_worker_with_recovery",
    ),
];

const CORE_EFFECT_INVALIDATION_CONTRACTS: &[(&str, &str)] = &[
    ("CancelManualPromptPreparation", "manual_prompt_workers"),
    ("InvalidateStopRequest", "stop_request_workers"),
];

fn verify_core_effect_totality_contract(
    effect_source: &str,
    runner_source: &str,
    turn_submission_source: &str,
) -> Result<(), String> {
    let effect_syntax = syn::parse_file(effect_source)
        .map_err(|error| format!("CoreEffect source must parse as Rust: {error}"))?;
    let runner_syntax = syn::parse_file(runner_source)
        .map_err(|error| format!("CoreEffectRunner source must parse as Rust: {error}"))?;
    let turn_submission_syntax = syn::parse_file(turn_submission_source)
        .map_err(|error| format!("turn submission source must parse as Rust: {error}"))?;

    let core_effect_enums = effect_syntax
        .items
        .iter()
        .filter_map(|item| match item {
            syn::Item::Enum(item)
                if item.ident == "CoreEffect" && !attributes_are_test_only(&item.attrs) =>
            {
                Some(item)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    if core_effect_enums.len() != 1 {
        return Err(format!(
            "expected one production CoreEffect enum, found {}",
            core_effect_enums.len()
        ));
    }
    let enum_variants = core_effect_enums[0]
        .variants
        .iter()
        .map(|variant| variant.ident.to_string())
        .collect::<HashSet<_>>();

    let mut launch_contracts = HashMap::new();
    for &(variant, launcher, sink) in CORE_EFFECT_LAUNCH_CONTRACTS {
        if launch_contracts
            .insert(variant.to_string(), (launcher, sink))
            .is_some()
        {
            return Err(format!(
                "duplicate launch contract for CoreEffect::{}",
                variant
            ));
        }
    }
    let mut invalidation_contracts = HashMap::new();
    for &(variant, worker_registry) in CORE_EFFECT_INVALIDATION_CONTRACTS {
        if invalidation_contracts
            .insert(variant.to_string(), worker_registry)
            .is_some()
        {
            return Err(format!(
                "duplicate invalidation contract for CoreEffect::{}",
                variant
            ));
        }
    }
    if launch_contracts
        .keys()
        .any(|variant| invalidation_contracts.contains_key(variant))
    {
        return Err("a CoreEffect variant cannot be both launched and invalidated".to_string());
    }
    let expected_variants = launch_contracts
        .keys()
        .chain(invalidation_contracts.keys())
        .cloned()
        .collect::<HashSet<_>>();
    if enum_variants != expected_variants {
        return Err(format!(
            "CoreEffect enum variants must exactly match the audited totality contracts ({})",
            core_effect_set_difference(&enum_variants, &expected_variants)
        ));
    }

    let run_effect = find_core_effect_runner_method(&runner_syntax, None, "run_effect", true)?;
    verify_core_effect_executor_signature(run_effect)?;
    let dispatch_match = match run_effect.block.stmts.as_slice() {
        [syn::Stmt::Expr(syn::Expr::Match(dispatch), None)]
            if expression_is_simple_path(dispatch.expr.as_ref(), &["effect"]) =>
        {
            dispatch
        }
        _ => {
            return Err(
                "CoreEffectRunner::run_effect must contain exactly one `match effect` expression"
                    .to_string(),
            );
        }
    };

    let mut dispatch_arms = HashMap::new();
    for arm in &dispatch_match.arms {
        if arm.guard.is_some() {
            return Err(format!(
                "CoreEffect dispatch arm at line {} must not use a match guard",
                arm.span().start().line
            ));
        }
        let variant = exact_core_effect_pattern_variant(&arm.pat).map_err(|error| {
            format!(
                "CoreEffect dispatch arm at line {} must use one exact CoreEffect variant pattern: {error}",
                arm.pat.span().start().line
            )
        })?;
        if dispatch_arms.insert(variant.clone(), arm).is_some() {
            return Err(format!(
                "CoreEffect::{variant} must have exactly one dispatch arm"
            ));
        }
    }
    let dispatched_variants = dispatch_arms.keys().cloned().collect::<HashSet<_>>();
    if dispatched_variants != enum_variants {
        return Err(format!(
            "CoreEffect match arms must exactly match the enum ({})",
            core_effect_set_difference(&dispatched_variants, &enum_variants)
        ));
    }

    for (variant, arm) in dispatch_arms {
        let syn::Expr::Block(body) = arm.body.as_ref() else {
            return Err(format!(
                "CoreEffect::{variant} dispatch must use an explicit block"
            ));
        };
        if let Some(contract) = invalidation_contracts.get(&variant) {
            verify_core_effect_invalidation_arm(&variant, &body.block, contract)?;
        } else {
            let contract = launch_contracts
                .get(&variant)
                .ok_or_else(|| format!("missing launch contract for CoreEffect::{variant}"))?;
            verify_core_effect_launch_arm(&variant, &body.block, contract.0)?;
        }
    }

    for &(launcher_name, sink) in launch_contracts.values() {
        let launcher = find_core_effect_runner_method(&runner_syntax, None, launcher_name, false)?;
        verify_core_effect_launcher(launcher, launcher_name, sink)?;
    }

    let turn_submission_worker =
        find_production_function(&turn_submission_syntax, "spawn_turn_submission_worker")?;
    verify_unconditional_worker_sink(
        "core_turn_submission::spawn_turn_submission_worker",
        &turn_submission_worker.block,
        &["spawn_worker_with_panic_fallback"],
        false,
    )?;

    let trait_run_effect = find_core_effect_runner_method(
        &runner_syntax,
        Some("CoreEffectExecutor"),
        "run_effect",
        false,
    )?;
    verify_core_effect_executor_signature(trait_run_effect)?;
    verify_exact_core_effect_trait_delegate(trait_run_effect)?;

    Ok(())
}

fn assert_core_effect_totality_rejects(
    effect_source: &str,
    runner_source: &str,
    turn_submission_source: &str,
    expected_error: &str,
) {
    let error =
        verify_core_effect_totality_contract(effect_source, runner_source, turn_submission_source)
            .expect_err("mutated CoreEffect contract must be rejected");
    assert!(
        error.contains(expected_error),
        "unexpected CoreEffect analyzer failure; expected `{expected_error}`, got `{error}`"
    );
}

fn core_effect_set_difference(actual: &HashSet<String>, expected: &HashSet<String>) -> String {
    let mut unexpected = actual.difference(expected).cloned().collect::<Vec<_>>();
    let mut missing = expected.difference(actual).cloned().collect::<Vec<_>>();
    unexpected.sort();
    missing.sort();
    format!("unexpected={unexpected:?}, missing={missing:?}")
}

fn find_core_effect_runner_method<'a>(
    syntax: &'a syn::File,
    trait_name: Option<&str>,
    method_name: &str,
    require_public: bool,
) -> Result<&'a syn::ImplItemFn, String> {
    let methods = syntax
        .items
        .iter()
        .filter_map(|item| match item {
            syn::Item::Impl(item)
                if !attributes_are_test_only(&item.attrs)
                    && type_is_simple_path(item.self_ty.as_ref(), &["CoreEffectRunner"])
                    && match (trait_name, item.trait_.as_ref()) {
                        (None, None) => true,
                        (Some(expected), Some((_, path, _))) => path_is_simple(path, &[expected]),
                        _ => false,
                    } =>
            {
                Some(item)
            }
            _ => None,
        })
        .flat_map(|item| item.items.iter())
        .filter_map(|item| match item {
            syn::ImplItem::Fn(method)
                if !attributes_are_test_only(&method.attrs)
                    && method.sig.ident == method_name
                    && (!require_public || matches!(method.vis, syn::Visibility::Public(_))) =>
            {
                Some(method)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    if methods.len() != 1 {
        let owner = trait_name.unwrap_or("CoreEffectRunner");
        return Err(format!(
            "expected one production {owner}::{method_name} method, found {}",
            methods.len()
        ));
    }
    Ok(methods[0])
}

fn find_production_function<'a>(
    syntax: &'a syn::File,
    function_name: &str,
) -> Result<&'a syn::ItemFn, String> {
    let functions = syntax
        .items
        .iter()
        .filter_map(|item| match item {
            syn::Item::Fn(function)
                if !attributes_are_test_only(&function.attrs)
                    && function.sig.ident == function_name =>
            {
                Some(function)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    if functions.len() != 1 {
        return Err(format!(
            "expected one production {function_name} function, found {}",
            functions.len()
        ));
    }
    Ok(functions[0])
}

fn verify_core_effect_executor_signature(method: &syn::ImplItemFn) -> Result<(), String> {
    let mut inputs = method.sig.inputs.iter();
    let Some(syn::FnArg::Receiver(receiver)) = inputs.next() else {
        return Err("run_effect must receive &self first".to_string());
    };
    if receiver.reference.is_none() || receiver.mutability.is_some() {
        return Err("run_effect must receive immutable &self".to_string());
    }
    let Some(syn::FnArg::Typed(effect)) = inputs.next() else {
        return Err("run_effect must receive effect: CoreEffect second".to_string());
    };
    if inputs.next().is_some()
        || !matches!(
            effect.pat.as_ref(),
            syn::Pat::Ident(ident)
                if ident.ident == "effect"
                    && ident.by_ref.is_none()
                    && ident.mutability.is_none()
                    && ident.subpat.is_none()
        )
        || !type_is_simple_path(effect.ty.as_ref(), &["CoreEffect"])
    {
        return Err("run_effect signature must be (&self, effect: CoreEffect)".to_string());
    }
    if !type_is_option_of(&method.sig.output, "CoreInput") {
        return Err("run_effect must return Option<CoreInput>".to_string());
    }
    Ok(())
}

fn type_is_option_of(output: &syn::ReturnType, inner_type: &str) -> bool {
    let syn::ReturnType::Type(_, ty) = output else {
        return false;
    };
    let syn::Type::Path(option) = ty.as_ref() else {
        return false;
    };
    if option.qself.is_some()
        || option.path.leading_colon.is_some()
        || option.path.segments.len() != 1
    {
        return false;
    }
    let segment = &option.path.segments[0];
    if segment.ident != "Option" {
        return false;
    }
    let syn::PathArguments::AngleBracketed(arguments) = &segment.arguments else {
        return false;
    };
    matches!(
        arguments.args.iter().collect::<Vec<_>>().as_slice(),
        [syn::GenericArgument::Type(inner)] if type_is_simple_path(inner, &[inner_type])
    )
}

fn type_is_simple_path(ty: &syn::Type, segments: &[&str]) -> bool {
    matches!(
        ty,
        syn::Type::Path(path) if path.qself.is_none() && path_is_simple(&path.path, segments)
    )
}

fn path_is_simple(path: &syn::Path, expected: &[&str]) -> bool {
    path.leading_colon.is_none()
        && path.segments.len() == expected.len()
        && path
            .segments
            .iter()
            .zip(expected)
            .all(|(segment, expected)| {
                segment.ident == *expected && matches!(segment.arguments, syn::PathArguments::None)
            })
}

fn expression_is_simple_path(expression: &syn::Expr, expected: &[&str]) -> bool {
    matches!(
        expression,
        syn::Expr::Path(path) if path.qself.is_none() && path_is_simple(&path.path, expected)
    )
}

fn exact_core_effect_pattern_variant(pattern: &syn::Pat) -> Result<String, &'static str> {
    let path = match pattern {
        syn::Pat::Struct(pattern) => &pattern.path,
        syn::Pat::TupleStruct(pattern) => &pattern.path,
        syn::Pat::Path(pattern) if pattern.qself.is_none() => &pattern.path,
        syn::Pat::Or(_) => return Err("or-patterns are forbidden"),
        syn::Pat::Wild(_) => return Err("wildcard patterns are forbidden"),
        _ => return Err("only struct, tuple-struct, or unit variant patterns are allowed"),
    };
    if path.leading_colon.is_some() || path.segments.len() != 2 {
        return Err("the pattern path must be exactly CoreEffect::<Variant>");
    }
    let mut segments = path.segments.iter();
    let core_effect = segments.next().expect("path length checked");
    let variant = segments.next().expect("path length checked");
    if core_effect.ident != "CoreEffect"
        || !matches!(core_effect.arguments, syn::PathArguments::None)
        || !matches!(variant.arguments, syn::PathArguments::None)
    {
        return Err("the pattern path must be exactly CoreEffect::<Variant>");
    }
    Ok(variant.ident.to_string())
}

fn verify_core_effect_invalidation_arm(
    variant: &str,
    body: &syn::Block,
    worker_registry: &str,
) -> Result<(), String> {
    let [invalidate_statement, none_statement] = body.stmts.as_slice() else {
        return Err(format!(
            "CoreEffect::{variant} must contain exact invalidate + None statements"
        ));
    };
    let syn::Stmt::Expr(syn::Expr::MethodCall(invalidate), Some(_)) = invalidate_statement else {
        return Err(format!(
            "CoreEffect::{variant} must call its worker-registry invalidate method directly"
        ));
    };
    if invalidate.method != "invalidate"
        || !expression_is_self_field(invalidate.receiver.as_ref(), worker_registry)
        || !matches!(
            invalidate.args.iter().collect::<Vec<_>>().as_slice(),
            [argument] if expression_is_field_path(argument, "correlation", "generation")
        )
    {
        return Err(format!(
            "CoreEffect::{variant} must call self.{}.invalidate(correlation.generation) exactly",
            worker_registry
        ));
    }
    if !statement_is_final_none(none_statement) {
        return Err(format!("CoreEffect::{variant} must end with None"));
    }
    let mut audit = CoreEffectDispatchVisitor::default();
    audit.visit_block(body);
    if !audit.spawn_calls.is_empty()
        || !audit.returns.is_empty()
        || audit.try_count != 0
        || audit.effect_completed_calls != 0
    {
        return Err(format!(
            "CoreEffect::{variant} invalidation must not launch, return, fail, or complete"
        ));
    }
    Ok(())
}

fn verify_core_effect_launch_arm(
    variant: &str,
    body: &syn::Block,
    launcher: &str,
) -> Result<(), String> {
    if !body.stmts.last().is_some_and(statement_is_final_none) {
        return Err(format!("CoreEffect::{variant} must end with None"));
    }

    let direct_launchers = body
        .stmts
        .iter()
        .filter_map(direct_self_spawn_statement)
        .collect::<Vec<_>>();
    if direct_launchers.len() != 1 || direct_launchers[0] != launcher {
        return Err(format!(
            "CoreEffect::{variant} must have one unconditional top-level launcher `self.{}(...)`; found {direct_launchers:?}",
            launcher
        ));
    }
    verify_core_effect_dispatch_shape(variant, body, launcher)?;

    let mut audit = CoreEffectDispatchVisitor::default();
    audit.visit_block(body);
    if audit.spawn_calls.len() != 1 || audit.spawn_calls[0] != launcher {
        return Err(format!(
            "CoreEffect::{variant} must call only its audited launcher `self.{}(...)`; found {:?}",
            launcher, audit.spawn_calls
        ));
    }
    if audit.try_count != 0 {
        return Err(format!(
            "CoreEffect::{variant} dispatch must not use ? before settlement"
        ));
    }

    if variant == "PollGithubReview" {
        if audit.returns.as_slice() != [CoreEffectReturnKind::EffectCompletedSome]
            || audit.effect_completed_calls != 1
            || body
                .stmts
                .iter()
                .filter(|statement| statement_is_exact_early_effect_completion(statement))
                .count()
                != 1
        {
            return Err(
                "CoreEffect::PollGithubReview may only use one exact early Some(CoreInput::EffectCompleted(...)) from a top-level let-else"
                    .to_string(),
            );
        }
    } else {
        if !audit.returns.is_empty() {
            return Err(format!(
                "CoreEffect::{variant} must not return from dispatch; completion must re-enter through the worker sink"
            ));
        }
        if audit.effect_completed_calls != 0 {
            return Err(format!(
                "CoreEffect::{variant} must not construct inline CoreInput::EffectCompleted"
            ));
        }
    }
    Ok(())
}

fn verify_core_effect_dispatch_shape(
    variant: &str,
    body: &syn::Block,
    launcher: &str,
) -> Result<(), String> {
    let shape_is_exact = match (variant, body.stmts.as_slice()) {
        ("SetupGithubReviewPolling", [setup_statement, launch_statement, none_statement]) => {
            statement_is_exact_github_review_setup_begin(setup_statement)
                && statement_is_exact_launcher(launch_statement, launcher)
                && statement_is_final_none(none_statement)
        }
        ("PollGithubReview", [lookup_statement, launch_statement, none_statement]) => {
            statement_is_exact_github_poll_service_lookup(lookup_statement)
                && statement_is_exact_launcher(launch_statement, launcher)
                && statement_is_final_none(none_statement)
        }
        ("PrepareManualPrompt", [register_statement, launch_statement, none_statement]) => {
            statement_is_exact_worker_registration(
                register_statement,
                "manual_prompt_workers",
                "request",
                &["correlation", "generation"],
            ) && statement_is_exact_launcher(launch_statement, launcher)
                && statement_is_final_none(none_statement)
        }
        (
            "RequestStopAllSessions" | "InterruptTurn",
            [register_statement, launch_statement, none_statement],
        ) => {
            statement_is_exact_worker_registration(
                register_statement,
                "stop_request_workers",
                "correlation",
                &["generation"],
            ) && statement_is_exact_launcher(launch_statement, launcher)
                && statement_is_final_none(none_statement)
        }
        (_, [launch_statement, none_statement]) => {
            statement_is_exact_launcher(launch_statement, launcher)
                && statement_is_final_none(none_statement)
        }
        _ => false,
    };
    if !shape_is_exact {
        return Err(format!(
            "CoreEffect::{variant} must use its exact audited dispatch shape before completion"
        ));
    }
    Ok(())
}

fn statement_is_exact_launcher(statement: &syn::Stmt, launcher: &str) -> bool {
    direct_self_spawn_statement(statement).as_deref() == Some(launcher)
}

fn statement_is_exact_github_review_setup_begin(statement: &syn::Stmt) -> bool {
    let syn::Stmt::Expr(syn::Expr::MethodCall(begin), Some(_)) = statement else {
        return false;
    };
    begin.method == "begin"
        && expression_is_self_field(begin.receiver.as_ref(), "github_review_polling_services")
        && matches!(
            begin.args.iter().collect::<Vec<_>>().as_slice(),
            [syn::Expr::MethodCall(clone)]
                if clone.method == "clone"
                    && clone.args.is_empty()
                    && expression_is_simple_path(clone.receiver.as_ref(), &["correlation"])
        )
}

fn statement_is_exact_worker_registration(
    statement: &syn::Stmt,
    worker_registry: &str,
    correlation_base: &str,
    correlation_fields: &[&str],
) -> bool {
    let syn::Stmt::Local(local) = statement else {
        return false;
    };
    if !matches!(
        &local.pat,
        syn::Pat::Ident(permit)
            if permit.ident == "permit"
                && permit.by_ref.is_none()
                && permit.mutability.is_none()
                && permit.subpat.is_none()
    ) {
        return false;
    }
    let Some(initializer) = &local.init else {
        return false;
    };
    if initializer.diverge.is_some() {
        return false;
    }
    let syn::Expr::MethodCall(register) = initializer.expr.as_ref() else {
        return false;
    };
    register.method == "register"
        && expression_is_self_field(register.receiver.as_ref(), worker_registry)
        && matches!(
            register.args.iter().collect::<Vec<_>>().as_slice(),
            [generation]
                if expression_is_field_chain(
                    generation,
                    correlation_base,
                    correlation_fields,
                )
        )
}

fn statement_is_exact_github_poll_service_lookup(statement: &syn::Stmt) -> bool {
    let syn::Stmt::Local(local) = statement else {
        return false;
    };
    if !matches!(
        &local.pat,
        syn::Pat::TupleStruct(some)
            if path_is_simple(&some.path, &["Some"])
                && matches!(
                    some.elems.iter().collect::<Vec<_>>().as_slice(),
                    [syn::Pat::Ident(service)]
                        if service.ident == "service"
                            && service.by_ref.is_none()
                            && service.mutability.is_none()
                            && service.subpat.is_none()
                )
    ) {
        return false;
    }
    let Some(initializer) = &local.init else {
        return false;
    };
    let syn::Expr::MethodCall(service_for) = initializer.expr.as_ref() else {
        return false;
    };
    service_for.method == "service_for"
        && expression_is_self_field(
            service_for.receiver.as_ref(),
            "github_review_polling_services",
        )
        && matches!(
            service_for.args.iter().collect::<Vec<_>>().as_slice(),
            [syn::Expr::Reference(reference)]
                if reference.mutability.is_none()
                    && expression_is_simple_path(
                        reference.expr.as_ref(),
                        &["setup_correlation"],
                    )
        )
        && statement_is_exact_early_effect_completion(statement)
}

fn direct_self_spawn_statement(statement: &syn::Stmt) -> Option<String> {
    let syn::Stmt::Expr(syn::Expr::MethodCall(call), Some(_)) = statement else {
        return None;
    };
    if !expression_is_simple_path(call.receiver.as_ref(), &["self"])
        || !call.method.to_string().starts_with("spawn_")
    {
        return None;
    }
    Some(call.method.to_string())
}

fn statement_is_final_none(statement: &syn::Stmt) -> bool {
    matches!(
        statement,
        syn::Stmt::Expr(expression, None)
            if expression_is_simple_path(expression, &["None"])
    )
}

fn expression_is_self_field(expression: &syn::Expr, expected_field: &str) -> bool {
    matches!(
        expression,
        syn::Expr::Field(field)
            if expression_is_simple_path(field.base.as_ref(), &["self"])
                && matches!(&field.member, syn::Member::Named(member) if member == expected_field)
    )
}

fn expression_is_field_path(
    expression: &syn::Expr,
    expected_base: &str,
    expected_field: &str,
) -> bool {
    matches!(
        expression,
        syn::Expr::Field(field)
            if expression_is_simple_path(field.base.as_ref(), &[expected_base])
                && matches!(&field.member, syn::Member::Named(member) if member == expected_field)
    )
}

fn expression_is_field_chain(
    expression: &syn::Expr,
    expected_base: &str,
    expected_fields: &[&str],
) -> bool {
    let Some((expected_field, parent_fields)) = expected_fields.split_last() else {
        return expression_is_simple_path(expression, &[expected_base]);
    };
    matches!(
        expression,
        syn::Expr::Field(field)
            if matches!(&field.member, syn::Member::Named(member) if member == *expected_field)
                && expression_is_field_chain(
                    field.base.as_ref(),
                    expected_base,
                    parent_fields,
                )
    )
}

fn statement_is_exact_early_effect_completion(statement: &syn::Stmt) -> bool {
    let syn::Stmt::Local(local) = statement else {
        return false;
    };
    let Some(initializer) = &local.init else {
        return false;
    };
    let Some((_, diverge)) = &initializer.diverge else {
        return false;
    };
    let syn::Expr::Block(diverge) = diverge.as_ref() else {
        return false;
    };
    matches!(
        diverge.block.stmts.as_slice(),
        [syn::Stmt::Expr(syn::Expr::Return(return_expression), Some(_))]
            if return_expression.expr.as_deref().is_some_and(expression_is_effect_completed_some)
    )
}

fn expression_is_effect_completed_some(expression: &syn::Expr) -> bool {
    let syn::Expr::Call(some) = expression else {
        return false;
    };
    if !expression_is_simple_path(some.func.as_ref(), &["Some"]) || some.args.len() != 1 {
        return false;
    }
    let Some(syn::Expr::Call(completed)) = some.args.first() else {
        return false;
    };
    expression_is_simple_path(completed.func.as_ref(), &["CoreInput", "EffectCompleted"])
        && completed.args.len() == 1
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CoreEffectReturnKind {
    None,
    EffectCompletedSome,
    Other,
}

#[derive(Default)]
struct CoreEffectDispatchVisitor {
    spawn_calls: Vec<String>,
    returns: Vec<CoreEffectReturnKind>,
    try_count: usize,
    effect_completed_calls: usize,
}

impl<'ast> Visit<'ast> for CoreEffectDispatchVisitor {
    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        if let syn::Expr::Path(path) = call.func.as_ref() {
            if let Some(last) = path.path.segments.last() {
                let name = last.ident.to_string();
                if worker_launch_name(&name) {
                    self.spawn_calls.push(name);
                }
            }
            if path.qself.is_none() && path_is_simple(&path.path, &["CoreInput", "EffectCompleted"])
            {
                self.effect_completed_calls += 1;
            }
        }
        visit::visit_expr_call(self, call);
    }

    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        let name = call.method.to_string();
        if worker_launch_name(&name) {
            self.spawn_calls.push(name);
        }
        visit::visit_expr_method_call(self, call);
    }

    fn visit_expr_return(&mut self, expression: &'ast syn::ExprReturn) {
        self.returns.push(match expression.expr.as_deref() {
            Some(value) if expression_is_simple_path(value, &["None"]) => {
                CoreEffectReturnKind::None
            }
            Some(value) if expression_is_effect_completed_some(value) => {
                CoreEffectReturnKind::EffectCompletedSome
            }
            _ => CoreEffectReturnKind::Other,
        });
        visit::visit_expr_return(self, expression);
    }

    fn visit_expr_try(&mut self, expression: &'ast syn::ExprTry) {
        self.try_count += 1;
        visit::visit_expr_try(self, expression);
    }
}

fn worker_launch_name(name: &str) -> bool {
    name == "spawn" || name.starts_with("spawn_")
}

fn verify_core_effect_launcher(
    method: &syn::ImplItemFn,
    launcher: &str,
    sink: &str,
) -> Result<(), String> {
    if !matches!(method.sig.output, syn::ReturnType::Default) {
        return Err(format!("CoreEffect launcher {launcher} must return unit"));
    }
    let expected_path = sink.split("::").collect::<Vec<_>>();
    verify_unconditional_worker_sink(
        launcher,
        &method.block,
        &expected_path,
        sink != "core_turn_submission::spawn_turn_submission_worker",
    )
}

fn verify_unconditional_worker_sink(
    owner: &str,
    body: &syn::Block,
    expected_path: &[&str],
    forbid_direct_completion: bool,
) -> Result<(), String> {
    let direct_sinks = body
        .stmts
        .iter()
        .filter_map(direct_function_call_statement_path)
        .filter(|path| {
            path.len() == expected_path.len()
                && path
                    .iter()
                    .zip(expected_path)
                    .all(|(actual, expected)| actual == expected)
        })
        .count();

    let mut launch_audit = WorkerSinkVisitor::default();
    launch_audit.visit_block(body);
    let expected_path_text = expected_path.join("::");
    if direct_sinks != 1
        || launch_audit.launch_calls.len() != 1
        || launch_audit.launch_calls[0] != expected_path_text
    {
        return Err(format!(
            "{owner} must call one audited top-level sink `{expected_path_text}(...)`; found direct={direct_sinks}, all={:?}",
            launch_audit.launch_calls
        ));
    }
    if forbid_direct_completion
        && (launch_audit.send_calls != 0 || launch_audit.effect_completed_calls != 0)
    {
        return Err(format!(
            "{owner} must not publish around its exactly-once completion sink"
        ));
    }

    let mut bypass_audit = OuterWorkerBypassVisitor::default();
    bypass_audit.visit_block(body);
    if bypass_audit.return_count != 0 || bypass_audit.try_count != 0 {
        return Err(format!(
            "{owner} must reach its top-level worker sink unconditionally (return={}, ?={})",
            bypass_audit.return_count, bypass_audit.try_count
        ));
    }
    Ok(())
}

fn direct_function_call_statement_path(statement: &syn::Stmt) -> Option<Vec<String>> {
    let syn::Stmt::Expr(syn::Expr::Call(call), Some(_)) = statement else {
        return None;
    };
    let syn::Expr::Path(path) = call.func.as_ref() else {
        return None;
    };
    if path.qself.is_some()
        || path.path.leading_colon.is_some()
        || path
            .path
            .segments
            .iter()
            .any(|segment| !matches!(segment.arguments, syn::PathArguments::None))
    {
        return None;
    }
    Some(
        path.path
            .segments
            .iter()
            .map(|segment| segment.ident.to_string())
            .collect(),
    )
}

#[derive(Default)]
struct WorkerSinkVisitor {
    launch_calls: Vec<String>,
    send_calls: usize,
    effect_completed_calls: usize,
}

impl<'ast> Visit<'ast> for WorkerSinkVisitor {
    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        if let syn::Expr::Path(path) = call.func.as_ref() {
            let path_text = path
                .path
                .segments
                .iter()
                .map(|segment| segment.ident.to_string())
                .collect::<Vec<_>>()
                .join("::");
            if path
                .path
                .segments
                .last()
                .is_some_and(|segment| worker_launch_name(&segment.ident.to_string()))
            {
                self.launch_calls.push(path_text);
            }
            if path.qself.is_none() && path_is_simple(&path.path, &["CoreInput", "EffectCompleted"])
            {
                self.effect_completed_calls += 1;
            }
        }
        visit::visit_expr_call(self, call);
    }

    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        let name = call.method.to_string();
        if worker_launch_name(&name) {
            self.launch_calls.push(format!("<method>::{name}"));
        }
        if name == "send" {
            self.send_calls += 1;
        }
        visit::visit_expr_method_call(self, call);
    }
}

#[derive(Default)]
struct OuterWorkerBypassVisitor {
    return_count: usize,
    try_count: usize,
}

impl<'ast> Visit<'ast> for OuterWorkerBypassVisitor {
    fn visit_expr_closure(&mut self, _expression: &'ast syn::ExprClosure) {}

    fn visit_expr_async(&mut self, _expression: &'ast syn::ExprAsync) {}

    fn visit_expr_return(&mut self, expression: &'ast syn::ExprReturn) {
        self.return_count += 1;
        visit::visit_expr_return(self, expression);
    }

    fn visit_expr_try(&mut self, expression: &'ast syn::ExprTry) {
        self.try_count += 1;
        visit::visit_expr_try(self, expression);
    }
}

fn verify_exact_core_effect_trait_delegate(method: &syn::ImplItemFn) -> Result<(), String> {
    let [syn::Stmt::Expr(syn::Expr::Call(delegate), None)] = method.block.stmts.as_slice() else {
        return Err(
            "CoreEffectExecutor::run_effect must delegate exactly with one tail expression"
                .to_string(),
        );
    };
    if !expression_is_simple_path(delegate.func.as_ref(), &["CoreEffectRunner", "run_effect"])
        || !matches!(
            delegate.args.iter().collect::<Vec<_>>().as_slice(),
            [receiver, effect]
                if expression_is_simple_path(receiver, &["self"])
                    && expression_is_simple_path(effect, &["effect"])
        )
    {
        return Err(
            "CoreEffectExecutor::run_effect must delegate exactly to CoreEffectRunner::run_effect(self, effect)"
                .to_string(),
        );
    }
    Ok(())
}

type MethodCallLocation = (String, usize);
type ImplMethodCallSummary = (String, Vec<MethodCallLocation>, bool);

fn top_level_impl_method_source(source: &str, method_name: &str) -> String {
    let syntax = syn::parse_file(source)
        .unwrap_or_else(|error| panic!("architecture source must parse as Rust: {error}"));
    let methods = syntax
        .items
        .iter()
        .filter_map(|item| match item {
            syn::Item::Impl(item) if !attributes_are_test_only(&item.attrs) => Some(item),
            _ => None,
        })
        .flat_map(|item| item.items.iter())
        .filter_map(|item| match item {
            syn::ImplItem::Fn(method)
                if !attributes_are_test_only(&method.attrs) && method.sig.ident == method_name =>
            {
                Some(method)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        methods.len(),
        1,
        "expected one non-test impl method named {method_name}"
    );
    let span = methods[0].span();
    source
        .lines()
        .skip(span.start().line.saturating_sub(1))
        .take(
            span.end()
                .line
                .saturating_sub(span.start().line)
                .saturating_add(1),
        )
        .collect::<Vec<_>>()
        .join("\n")
}

fn top_level_function_source(source: &str, function_name: &str) -> String {
    let syntax = syn::parse_file(source)
        .unwrap_or_else(|error| panic!("architecture source must parse as Rust: {error}"));
    let functions = syntax
        .items
        .iter()
        .filter_map(|item| match item {
            syn::Item::Fn(function)
                if !attributes_are_test_only(&function.attrs)
                    && function.sig.ident == function_name =>
            {
                Some(function)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        functions.len(),
        1,
        "expected one non-test function named {function_name}"
    );
    let span = functions[0].span();
    source
        .lines()
        .skip(span.start().line.saturating_sub(1))
        .take(
            span.end()
                .line
                .saturating_sub(span.start().line)
                .saturating_add(1),
        )
        .collect::<Vec<_>>()
        .join("\n")
}

fn top_level_impl_method_calls(source: &str) -> Vec<ImplMethodCallSummary> {
    let syntax = syn::parse_file(source)
        .unwrap_or_else(|error| panic!("architecture source must parse as Rust: {error}"));
    let mut methods = Vec::new();
    for item in syntax.items {
        let syn::Item::Impl(item) = item else {
            continue;
        };
        if attributes_are_test_only(&item.attrs) {
            continue;
        }
        for item in item.items {
            let syn::ImplItem::Fn(method) = item else {
                continue;
            };
            if attributes_are_test_only(&method.attrs) {
                continue;
            }
            let mut visitor = MethodCallLineVisitor::default();
            visitor.visit_block(&method.block);
            methods.push((
                method.sig.ident.to_string(),
                visitor.calls,
                method
                    .block
                    .stmts
                    .first()
                    .is_some_and(statement_is_planning_reset_busy_return_guard),
            ));
        }
    }
    methods
}

fn statement_is_planning_reset_busy_return_guard(statement: &syn::Stmt) -> bool {
    let syn::Stmt::Expr(syn::Expr::If(guard), None) = statement else {
        return false;
    };
    if guard.else_branch.is_some() {
        return false;
    }
    let syn::Expr::MethodCall(condition) = guard.cond.as_ref() else {
        return false;
    };
    if condition.method != "planning_workspace_operation_blocks_direct_mutation"
        || !condition.args.is_empty()
        || !matches!(
            condition.receiver.as_ref(),
            syn::Expr::Path(receiver) if receiver.qself.is_none() && receiver.path.is_ident("self")
        )
    {
        return false;
    }
    matches!(
        guard.then_branch.stmts.as_slice(),
        [syn::Stmt::Expr(syn::Expr::Return(return_expression), Some(_))]
            if return_expression.expr.is_none()
    )
}

#[derive(Default)]
struct MethodCallLineVisitor {
    calls: Vec<(String, usize)>,
}

impl<'ast> Visit<'ast> for MethodCallLineVisitor {
    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        self.calls
            .push((call.method.to_string(), call.method.span().start().line));
        visit::visit_expr_method_call(self, call);
    }
}

#[derive(Default)]
struct TestOnlyItemRangeVisitor {
    ranges: Vec<(usize, usize)>,
}

impl<'ast> Visit<'ast> for TestOnlyItemRangeVisitor {
    fn visit_item(&mut self, item: &'ast syn::Item) {
        if let Some(range) = test_only_line_range(item_attributes(item), item) {
            self.ranges.push(range);
            return;
        }
        visit::visit_item(self, item);
    }

    fn visit_impl_item(&mut self, item: &'ast syn::ImplItem) {
        if let Some(range) = test_only_line_range(impl_item_attributes(item), item) {
            self.ranges.push(range);
            return;
        }
        visit::visit_impl_item(self, item);
    }

    fn visit_trait_item(&mut self, item: &'ast syn::TraitItem) {
        if let Some(range) = test_only_line_range(trait_item_attributes(item), item) {
            self.ranges.push(range);
            return;
        }
        visit::visit_trait_item(self, item);
    }

    fn visit_foreign_item(&mut self, item: &'ast syn::ForeignItem) {
        if let Some(range) = test_only_line_range(foreign_item_attributes(item), item) {
            self.ranges.push(range);
            return;
        }
        visit::visit_foreign_item(self, item);
    }
}

fn test_only_line_range<T: Spanned>(
    attributes: Option<&[syn::Attribute]>,
    item: &T,
) -> Option<(usize, usize)> {
    let attributes = attributes.filter(|attributes| attributes_are_test_only(attributes))?;
    let item_span = item.span();
    let start = attributes.first().map_or_else(
        || item_span.start().line,
        |attribute| attribute.span().start().line,
    );
    Some((start, item_span.end().line))
}

fn rust_code_without_comments_and_literals(source: &str) -> String {
    let chars = source.chars().collect::<Vec<_>>();
    let mut output = String::with_capacity(source.len());
    let mut index = 0usize;

    while index < chars.len() {
        if chars[index] == '/' && chars.get(index + 1) == Some(&'/') {
            while index < chars.len() && chars[index] != '\n' {
                output.push(' ');
                index += 1;
            }
            continue;
        }

        if chars[index] == '/' && chars.get(index + 1) == Some(&'*') {
            let mut depth = 1usize;
            output.push(' ');
            output.push(' ');
            index += 2;
            while index < chars.len() && depth > 0 {
                if chars[index] == '/' && chars.get(index + 1) == Some(&'*') {
                    output.push(' ');
                    output.push(' ');
                    index += 2;
                    depth += 1;
                } else if chars[index] == '*' && chars.get(index + 1) == Some(&'/') {
                    output.push(' ');
                    output.push(' ');
                    index += 2;
                    depth -= 1;
                } else {
                    push_masked_character(&mut output, chars[index]);
                    index += 1;
                }
            }
            continue;
        }

        if let Some((quote_index, hash_count)) = raw_string_opening(&chars, index) {
            while index <= quote_index {
                output.push(' ');
                index += 1;
            }
            while index < chars.len() {
                if chars[index] == '"'
                    && (0..hash_count).all(|offset| chars.get(index + 1 + offset) == Some(&'#'))
                {
                    output.push(' ');
                    index += 1;
                    for _ in 0..hash_count {
                        output.push(' ');
                        index += 1;
                    }
                    break;
                }
                push_masked_character(&mut output, chars[index]);
                index += 1;
            }
            continue;
        }

        if chars[index] == '"' {
            output.push(' ');
            index += 1;
            let mut escaped = false;
            while index < chars.len() {
                let character = chars[index];
                push_masked_character(&mut output, character);
                index += 1;
                if escaped {
                    escaped = false;
                } else if character == '\\' {
                    escaped = true;
                } else if character == '"' {
                    break;
                }
            }
            continue;
        }

        if let Some(end) = char_literal_end(&chars, index) {
            while index <= end {
                push_masked_character(&mut output, chars[index]);
                index += 1;
            }
            continue;
        }

        output.push(chars[index]);
        index += 1;
    }

    output
}

fn raw_string_opening(chars: &[char], start: usize) -> Option<(usize, usize)> {
    let mut index = start;
    if chars.get(index) == Some(&'b') {
        index += 1;
    }
    if chars.get(index) != Some(&'r') {
        return None;
    }
    index += 1;
    let hash_start = index;
    while chars.get(index) == Some(&'#') {
        index += 1;
    }
    (chars.get(index) == Some(&'"')).then_some((index, index - hash_start))
}

fn char_literal_end(chars: &[char], start: usize) -> Option<usize> {
    if chars.get(start) != Some(&'\'') {
        return None;
    }
    let first = *chars.get(start + 1)?;
    if first == '\\' {
        let mut index = start + 2;
        while let Some(character) = chars.get(index) {
            if *character == '\'' {
                return Some(index);
            }
            if *character == '\n' {
                return None;
            }
            index += 1;
        }
        return None;
    }
    (chars.get(start + 2) == Some(&'\'')).then_some(start + 2)
}

fn push_masked_character(output: &mut String, character: char) {
    output.push(if character == '\n' { '\n' } else { ' ' });
}

fn brace_delta(line: &str) -> isize {
    line.chars()
        .fold(0isize, |depth, character| match character {
            '{' => depth + 1,
            '}' => depth - 1,
            _ => depth,
        })
}

fn is_comment_only_line(line: &str) -> bool {
    let trimmed = line.trim_start();
    trimmed.starts_with("//") || trimmed.starts_with("/*") || trimmed.starts_with('*')
}

#[test]
fn git_commands_go_through_one_environment_isolating_builder() {
    // A test run started from a git hook or an agent shell can inherit GIT_DIR. Then `git -C <fixture>` runs
    // `init`, `config user.*`, `commit`, and `reset` in the real work repository. 123 commits left this
    // repository with the test identity `Akra Test <akra@example.invalid>` that way. Production git goes
    // through `git_subprocess`; test git goes through `test_utils::git_command` (or the same helper in an
    // integration test file), and both drop every inherited GIT_* variable.
    const RAW_GIT: &str = "Command::new(\"git\")";
    let allowed_raw_git = [
        // the production hardening boundary and its own poisoned-environment tests
        ("crates/verification-native/src/git_command.rs", Some(5)),
        ("crates/verification-native/src/test_support.rs", Some(1)),
        // the one test builder per crate
        ("crates/platform/src/test_utils.rs", Some(1)),
        ("tests/native_validation_scripts.rs", Some(1)),
        ("tests/repository_hygiene.rs", Some(1)),
        // string fixtures for the semantic reference scanner
        ("tests/architecture_boundaries.rs", None),
    ];
    let mut violations = Vec::new();
    for root in ["src", "tests", "crates"] {
        for file in rust_files_under(Path::new(root)) {
            let path = file.to_string_lossy().replace('\\', "/");
            let source = fs::read_to_string(&file).expect("rust source should load");
            let count = source.matches(RAW_GIT).count();
            if count == 0 {
                continue;
            }
            match allowed_raw_git.iter().find(|(allowed, _)| *allowed == path) {
                Some((_, None)) => {}
                Some((_, Some(expected))) if *expected == count => {}
                _ => violations.push(format!("{path}: {count}")),
            }
        }
    }
    assert!(
        violations.is_empty(),
        "raw git commands inherit the caller's GIT_DIR; use test_utils::git_command or git_subprocess: {violations:?}"
    );
}

fn rust_files_under(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    collect_rust_files(root, &mut files);
    files.sort();
    files
}

/// The root crate and the layer crates that left it (plan 50).
fn product_sources(repo_root: &Path) -> Vec<PathBuf> {
    [
        "src",
        "crates/domain/src",
        "crates/outbound/src",
        "crates/platform/src",
        "crates/ports/src",
        "crates/services/src",
    ]
    .iter()
    .flat_map(|root| rust_files_under(&repo_root.join(root)))
    .collect()
}

fn rust_files_for_path(root: &Path) -> Vec<PathBuf> {
    if root.is_file() {
        if root.extension().and_then(|value| value.to_str()) == Some("rs") {
            return vec![root.to_path_buf()];
        }
        return Vec::new();
    }
    rust_files_under(root)
}

fn collect_rust_files(path: &Path, files: &mut Vec<PathBuf>) {
    if !path.exists() {
        return;
    }

    if path.is_file() {
        if path.extension().and_then(|value| value.to_str()) == Some("rs") {
            files.push(path.to_path_buf());
        }
        return;
    }

    for entry in fs::read_dir(path).unwrap_or_else(|error| {
        panic!("failed to read directory {}: {error}", path.display());
    }) {
        let entry = entry.unwrap_or_else(|error| {
            panic!(
                "failed to read directory entry in {}: {error}",
                path.display()
            );
        });
        collect_rust_files(&entry.path(), files);
    }
}

fn is_test_only_path(path: &Path) -> bool {
    let file_name = path
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or_default();

    file_name == "tests.rs"
        || file_name == "test_helpers.rs"
        || file_name == "test_support.rs"
        || file_name == "fixtures.rs"
        || file_name == "contract_tests.rs"
        || file_name.ends_with("_tests.rs")
        || path.components().any(|component| match component {
            Component::Normal(value) => {
                value == "tests"
                    || value == "test_support"
                    || value == "snapshots"
                    || value == "fixtures"
                    || value.to_string_lossy().ends_with("_tests")
            }
            _ => false,
        })
}

fn relative_path(repo_root: &Path, path: &Path) -> String {
    path.strip_prefix(repo_root)
        .unwrap_or(path)
        .components()
        .map(|component| component.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn forbids_time_completion_and_direct_git_writes() {
    let root = repo_root();
    let validator_sources = [
        "crates/services/src/application/service/parallel_mode/pr_validation.rs",
        "crates/outbound/src/adapter/outbound/github/pr_validation.rs",
    ];
    let forbidden_operations = [
        "std::thread::sleep",
        "tokio::time::sleep",
        ".sleep(",
        "Command::new(\"git\")",
        "git push",
        "git merge",
        "git rebase",
        "git checkout",
        "git commit",
    ];

    for relative_path in validator_sources {
        let source = std::fs::read_to_string(root.join(relative_path))
            .unwrap_or_else(|error| panic!("failed to read {relative_path}: {error}"));
        for forbidden in forbidden_operations {
            assert!(
                !source.contains(forbidden),
                "{relative_path} must not contain `{forbidden}`"
            );
        }
    }

    let service_source = std::fs::read_to_string(
        root.join("crates/services/src/application/service/parallel_mode/pr_validation.rs"),
    )
    .expect("validator service source must be readable");
    assert!(
        service_source.contains("snapshot.is_successfully_complete("),
        "validation settlement must be gated by successful evidence"
    );
    assert!(
        !service_source.contains("snapshot.is_terminally_complete()"),
        "terminal-but-failed evidence must not settle validation"
    );
}

#[test]
fn pr_validation_scheduler_is_composition_owned_and_not_driven_by_control_plane_refreshes() {
    let root = repo_root();
    let effect_runner = std::fs::read_to_string(root.join(
        "crates/services/src/application/service/parallel_mode/control_plane/effect_runner.rs",
    ))
    .expect("control-plane effect runner source must be readable");
    assert!(
        !effect_runner.contains("poll_pr_validation"),
        "control-plane refresh/tick effects must never drive GitHub validation polling"
    );

    let scheduler =
        std::fs::read_to_string(root.join(
            "crates/services/src/application/service/parallel_mode/pr_validation_scheduler.rs",
        ))
        .expect("PR validation scheduler source must be readable");
    assert!(scheduler.contains("load_due_runtime_pr_validation_record_keys"));
    assert!(scheduler.contains("try_claim_runtime_pr_validation_poll"));
    assert!(scheduler.contains("pub fn start(service: PrValidationSchedulerService)"));

    let production = std::fs::read_to_string(root.join("src/composition/production.rs"))
        .expect("production composition source must be readable");
    assert!(production.contains("build_pr_validation_scheduler_runtime"));
    assert!(production.contains("PrValidationSchedulerRuntime::start"));
    assert!(production.contains("with_pr_validation_scheduler(scheduler)"));
}
