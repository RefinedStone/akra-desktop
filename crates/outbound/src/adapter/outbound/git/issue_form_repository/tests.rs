use super::*;

mod ref_contention;

#[test]
fn git_version_gate_accepts_platform_suffixes_and_rejects_older_durability_contracts() {
    assert!(supported_git_version("git version 2.43.0"));
    assert!(supported_git_version("git version 2.53.0.windows.1"));
    assert!(!supported_git_version("git version 2.42.9"));
    assert!(!supported_git_version("unknown"));
}

#[cfg(windows)]
#[test]
fn git_arguments_keep_unc_roots_and_do_not_reinterpret_other_extended_paths() {
    assert_eq!(
        git_path_argument(r"\\?\UNC\server\share\project\.git"),
        r"\\server\share\project\.git"
    );
    assert_eq!(
        git_path_argument(r"\\?\C:\workspace\project\.git"),
        r"C:\workspace\project\.git"
    );
    let other_extended = r"\\?\Volume{synthetic-volume}\project\.git";
    assert_eq!(git_path_argument(other_extended), other_extended);
}
