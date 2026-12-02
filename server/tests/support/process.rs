use std::{
    path::Path,
    process::{Command, Stdio},
};

/// Different startup configurations always run in different OS processes.
pub fn isolated_command(binary: &str, root: &Path, config_path: &Path) -> Command {
    let mut command = Command::new(binary);
    command
        .current_dir(root)
        .env_clear()
        .env("CYDER_CONFIG_PATH", config_path)
        .stdin(Stdio::null());
    command
}

#[test]
fn commands_do_not_inherit_process_configuration() {
    let root = tempfile::tempdir().unwrap();
    let first = isolated_command("synthetic", root.path(), &root.path().join("first"));
    let second = isolated_command("synthetic", root.path(), &root.path().join("second"));
    let first_environment: Vec<_> = first.get_envs().collect();
    let second_environment: Vec<_> = second.get_envs().collect();
    assert_eq!(first_environment.len(), 1);
    assert_eq!(second_environment.len(), 1);
    assert_ne!(first_environment, second_environment);
    assert_eq!(first.get_current_dir(), Some(root.path()));
}
