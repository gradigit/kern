use super::*;
use crate::test_dirs::scratch_dir;

#[test]
fn windows_returns_the_original_to_the_staging_owner_until_cleanup() {
    let dir = scratch_dir("backup");
    let path = dir.join("resume 한글.md");
    fs::write(&path, b"before").unwrap();
    let mut pending = prepare_write(&path, b"after").unwrap();
    let backup = pending.recovery.as_ref().unwrap().original.clone();
    assert!(!backup.exists());
    pending.install().unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"after");
    assert_eq!(fs::read(&backup).unwrap(), b"before");
    drop(pending);
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
}

#[test]
fn a_late_failure_restores_the_old_name_and_returns_the_original_save_error() {
    let dir = scratch_dir("restore");
    let path = dir.join("résumé 한글.md");
    fs::write(&path, b"old contents").unwrap();
    let error = with_backup(&path, |backup| {
        assert_eq!(backup.file_name(), path.file_name());
        assert_eq!(backup.parent().unwrap().parent(), Some(dir.as_path()));
        assert!(!backup.exists());
        fs::rename(&path, backup).unwrap();
        Err(io::Error::from_raw_os_error(1177))
    })
    .unwrap_err();
    assert_eq!(error.raw_os_error(), Some(1177));
    assert!(recovery_message(&error).is_none());
    assert_eq!(fs::read(&path).unwrap(), b"old contents");
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
}

#[test]
fn a_new_file_blocks_restoration_without_losing_either_file() {
    let dir = scratch_dir("recovery");
    let path = dir.join("note 한글.md");
    fs::write(&path, b"original").unwrap();
    let mut saved = PathBuf::new();
    let error = with_backup(&path, |backup| {
        saved = backup.to_owned();
        fs::rename(&path, backup).unwrap();
        fs::write(&path, b"external").unwrap();
        Err(io::Error::from_raw_os_error(1177))
    })
    .unwrap_err();
    let message = recovery_message(&error).expect("autosave needs the exact recovery path");
    assert!(message.ends_with(saved.to_str().unwrap()));
    assert_eq!(fs::read(&path).unwrap(), b"external");
    assert_eq!(fs::read(&saved).unwrap(), b"original");
    write_atomic(&path, "then explicitly saved").unwrap();
    assert_eq!(fs::read(&saved).unwrap(), b"original");
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
}

#[test]
fn failures_before_the_swap_leave_the_old_name_and_no_backup() {
    let dir = scratch_dir("early");
    let path = dir.join("settings.json");
    fs::write(&path, b"intact").unwrap();
    for code in [32, 1175, 1176] {
        let error = with_backup(&path, |_| Err(io::Error::from_raw_os_error(code))).unwrap_err();
        assert_eq!(error.raw_os_error(), Some(code));
        assert!(recovery_message(&error).is_none());
        assert_eq!(fs::read(&path).unwrap(), b"intact");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
    }
}
