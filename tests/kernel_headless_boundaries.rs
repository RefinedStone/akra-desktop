//! R5: this test reads only headless layers, never TUI sources.
use std::fs;
use std::path::{Path, PathBuf};
use syn::visit::{self, Visit};

#[derive(Clone, Copy)]
enum Scope {
    Domain,
    Application,
    Core,
    Composition,
}
fn is_forbidden(parts: &[String], _scope: Scope) -> bool {
    // Existing architecture_boundaries tests still guard general hexagonal
    // imports. This guard specifically retains the UI-free kernel contract,
    // including cfg(test) imports and helper files. A test double may use a
    // concrete infrastructure adapter; it must never pull in the TUI.
    let seg: Vec<&str> = parts.iter().map(String::as_str).collect();
    seg.starts_with(&["ratatui"])
        || seg.starts_with(&["crossterm"])
        || seg
            .windows(3)
            .any(|part| part == ["adapter", "inbound", "tui"])
}
struct Auditor {
    scope: Scope,
    errors: Vec<String>,
}
impl Auditor {
    fn inspect(&mut self, parts: &[String]) {
        if is_forbidden(parts, self.scope) {
            self.errors.push(parts.join("::"));
        }
    }
    fn inspect_use(&mut self, tree: &syn::UseTree, prefix: Vec<String>) {
        match tree {
            syn::UseTree::Path(p) => {
                let mut pfx = prefix;
                pfx.push(p.ident.to_string());
                self.inspect_use(&p.tree, pfx);
            }
            syn::UseTree::Name(n) => {
                let mut pfx = prefix;
                pfx.push(n.ident.to_string());
                self.inspect(&pfx);
            }
            syn::UseTree::Rename(n) => {
                let mut pfx = prefix;
                pfx.push(n.ident.to_string());
                self.inspect(&pfx);
            }
            syn::UseTree::Glob(_) => self.inspect(&prefix),
            syn::UseTree::Group(g) => {
                for item in &g.items {
                    self.inspect_use(item, prefix.clone());
                }
            }
        }
    }
}
impl<'ast> Visit<'ast> for Auditor {
    fn visit_item_use(&mut self, item: &'ast syn::ItemUse) {
        self.inspect_use(&item.tree, Vec::new());
        visit::visit_item_use(self, item);
    }
    fn visit_path(&mut self, path: &'ast syn::Path) {
        self.inspect(
            &path
                .segments
                .iter()
                .map(|s| s.ident.to_string())
                .collect::<Vec<_>>(),
        );
        visit::visit_path(self, path);
    }
}
fn violations(source: &str, scope: Scope) -> Vec<String> {
    let ast = syn::parse_file(source).expect("valid Rust source");
    let mut audit = Auditor {
        scope,
        errors: Vec::new(),
    };
    audit.visit_file(&ast);
    audit.errors
}
fn rust_files(root: &Path) -> Vec<PathBuf> {
    if root.is_file() {
        return vec![root.to_path_buf()];
    }
    let mut files = Vec::new();
    for item in fs::read_dir(root).unwrap_or_else(|e| panic!("{}: {e}", root.display())) {
        let path = item.unwrap().path();
        if path.is_dir() {
            files.extend(rust_files(&path));
        } else if path.extension().is_some_and(|s| s == "rs") {
            files.push(path);
        }
    }
    files.sort();
    files
}
fn assert_no_dependency(root: &str, scope: Scope) {
    let full = Path::new(env!("CARGO_MANIFEST_DIR")).join(root);
    let files = rust_files(&full);
    assert!(!files.is_empty(), "missing headless source {root}");
    let mut found = Vec::new();
    for file in files {
        let source = fs::read_to_string(&file).unwrap();
        for violation in violations(&source, scope) {
            found.push(format!("{}: {violation}", file.display()));
        }
    }
    assert!(
        found.is_empty(),
        "headless dependency violations:\n{}",
        found.join("\n")
    );
}
#[test]
fn domain_application_and_core_never_import_concrete_ui_even_in_tests() {
    assert_no_dependency("crates/domain/src/domain", Scope::Domain);
    assert_no_dependency("crates/ports/src/application", Scope::Application);
    assert_no_dependency("crates/services/src/application", Scope::Application);
    assert_no_dependency("src/application", Scope::Application);
    assert_no_dependency("src/core", Scope::Core);
}
#[test]
fn kernel_assembly_stays_ui_independent() {
    for root in [
        "src/composition/kernel_host.rs",
        "src/composition/kernel_host",
        "src/composition/native_client_runtime.rs",
        "src/composition/native_client_runtime",
        "src/composition/repository_kernel.rs",
        "src/composition/repository_kernel",
    ] {
        if Path::new(env!("CARGO_MANIFEST_DIR")).join(root).exists() {
            assert_no_dependency(root, Scope::Composition);
        }
    }
}
#[test]
fn fake_test_only_and_aliased_ui_imports_are_detected() {
    assert!(
        !violations(
            "#[cfg(test)] mod tests { use crate::{adapter::inbound::tui::NativeTuiApp as UI}; }",
            Scope::Core
        )
        .is_empty()
    );
    assert!(!violations("use ratatui::{style::Color};", Scope::Composition).is_empty());
    assert!(
        !violations(
            "fn f() { crate::adapter::inbound::tui::run(); }",
            Scope::Core
        )
        .is_empty()
    );
}
#[test]
fn internal_field_reordering_and_textual_mentions_are_accepted() {
    for source in [
        "struct Slice { first: String, second: usize } // crate::adapter::inbound::tui",
        "struct Slice { second: usize, first: String } // crate::adapter::inbound::tui",
    ] {
        assert!(violations(source, Scope::Core).is_empty());
    }
}
#[test]
fn unjournaled_issue_publisher_is_not_constructed_by_kernel_or_composition() {
    struct PublisherAudit(Vec<String>);
    impl<'ast> Visit<'ast> for PublisherAudit {
        fn visit_path(&mut self, p: &'ast syn::Path) {
            if p.segments.iter().any(|s| s.ident == "IssuePublishService") {
                self.0.push(p.to_token_stream().to_string());
            }
            visit::visit_path(self, p);
        }
    }
    use quote::ToTokens;
    for location in ["src/core", "src/composition"] {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(location);
        for file in rust_files(&root) {
            let mut check = PublisherAudit(Vec::new());
            check.visit_file(&syn::parse_file(&fs::read_to_string(&file).unwrap()).unwrap());
            assert!(
                check.0.is_empty(),
                "{} bypasses issue publish journal: {:?}",
                file.display(),
                check.0
            );
        }
    }
}

#[test]
fn headless_production_assembly_is_clipboard_and_tui_free() {
    use quote::ToTokens;
    let source = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("src/composition/production.rs"),
    )
    .expect("production assembly source");
    let syntax = syn::parse_file(&source).expect("valid Rust production assembly");
    for name in [
        "build_headless_kernel_runtime",
        "build_native_application_for_workspace",
    ] {
        let function = syntax
            .items
            .iter()
            .find_map(|item| {
                let syn::Item::Fn(function) = item else {
                    return None;
                };
                (function.sig.ident == name).then_some(function)
            })
            .unwrap_or_else(|| panic!("missing headless production boundary {name}"));
        let body = function.block.to_token_stream().to_string();
        for forbidden in [
            "NativeTuiApplicationComposition",
            "BoundNativeTuiApplication",
            "CompositionClipboardImageProbeTrigger",
            "PlatformClipboardImageAdapter",
            "clipboard_image_probe_trigger",
        ] {
            assert!(
                !body.contains(forbidden),
                "{name} must not construct a TUI/clipboard dependency: {forbidden}"
            );
        }
    }
    let headless = syntax
        .items
        .iter()
        .find_map(|item| {
            let syn::Item::Fn(f) = item else { return None };
            (f.sig.ident == "build_headless_kernel_runtime").then_some(f)
        })
        .unwrap()
        .block
        .to_token_stream()
        .to_string();
    assert!(
        headless.contains("into_headless_runtime"),
        "headless kernel must use the direct runtime assembly"
    );
    for forbidden in ["tui_kernel_client", "CompositionClipboardImageProbeTrigger"] {
        assert!(
            !syntax.to_token_stream().to_string().contains(forbidden),
            "the production wiring must not reintroduce {forbidden}"
        );
    }
}
