use std::path::PathBuf;

use pkb_engine::paths::Paths;
use tempfile::tempdir;

#[test]
fn global_paths_resolve_under_dsh_home_pkb_and_create_layout() {
    let home = tempdir().expect("temp dsh home");
    let paths = Paths::global(home.path());

    assert_eq!(paths.root, home.path().join("pkb"));

    paths.ensure_layout().expect("create global vault layout");

    assert!(paths.root.join("originals").is_dir());
    assert!(paths.root.join("notes").is_dir());
    assert!(paths.root.join("index").is_dir());
}

#[test]
fn project_paths_resolve_under_dot_pkb_and_create_layout() {
    let project = tempdir().expect("temp project root");
    let paths = Paths::project(project.path());

    assert_eq!(paths.root, project.path().join(".pkb"));

    paths.ensure_layout().expect("create project vault layout");

    assert!(paths.root.join("originals").is_dir());
    assert!(paths.root.join("notes").is_dir());
    assert!(paths.root.join("index").is_dir());
}

#[test]
fn layout_helpers_point_at_expected_subdirs() {
    let root = PathBuf::from("/tmp/pkb-fixture");
    let paths = Paths { root: root.clone() };
    assert_eq!(paths.originals(), root.join("originals"));
    assert_eq!(paths.notes(), root.join("notes"));
    assert_eq!(paths.index_dir(), root.join("index"));
}
