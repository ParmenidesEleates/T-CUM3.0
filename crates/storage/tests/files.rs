// SPDX-License-Identifier: AGPL-3.0-only
use bot_storage::{MAX_BYTES, read_optional, replace};
use std::{fs, io, path::Path};

fn isolated(test: impl FnOnce(&Path)) {
    for index in 0_u64.. {
        let dir = std::env::temp_dir().join(format!("tcum-storage-{}-{index}", std::process::id()));
        match fs::create_dir(&dir) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => panic!("{e}"),
            Ok(()) => {
                test(&dir);
                fs::remove_dir_all(dir).unwrap();
                return;
            }
        }
    }
}

#[test]
fn first_write_and_replacement_leave_only_the_current_file() {
    isolated(|dir| {
        let path = dir.join("sub").join("data.bin");
        assert!(read_optional(&path).unwrap().is_none());
        replace(&path, b"primero").unwrap();
        assert_eq!(read_optional(&path).unwrap().unwrap(), b"primero");
        replace(&path, b"dos").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"dos");
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    });
}

#[test]
fn an_obstruction_keeps_the_previous_commit_and_allows_retry() {
    isolated(|dir| {
        let path = dir.join("data.json");
        let block = path.with_extension("tmp");
        replace(&path, b"anterior").unwrap();
        fs::create_dir(&block).unwrap();
        assert!(replace(&path, b"cambio").is_err());
        assert_eq!(fs::read(&path).unwrap(), b"anterior");
        assert!(read_optional(&block).is_err());
        fs::remove_dir(block).unwrap();
        replace(&path, b"cambio").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"cambio");
    });
}

#[test]
fn never_truncates_an_existing_temporary_file() {
    isolated(|dir| {
        let path = dir.join("data.bin");
        let old = path.with_extension("tmp");
        fs::write(&old, b"recuperable").unwrap();
        replace(&path, b"nuevo").unwrap();
        assert_eq!(fs::read(old).unwrap(), b"recuperable");
        assert_eq!(fs::read(path).unwrap(), b"nuevo");
    });
}

#[test]
fn oversized_input_is_rejected_before_loading_or_publishing_it() {
    isolated(|dir| {
        let path = dir.join("data.bin");
        fs::File::create(&path)
            .unwrap()
            .set_len(MAX_BYTES as u64 + 1)
            .unwrap();
        assert_eq!(
            read_optional(&path).unwrap_err().kind(),
            io::ErrorKind::FileTooLarge
        );
        replace(&path, b"ok").unwrap();
        assert!(replace(&path, &vec![0; MAX_BYTES + 1]).is_err());
        assert_eq!(fs::read(path).unwrap(), b"ok");
    });
}

#[cfg(unix)]
#[test]
fn refuses_links_for_both_destination_and_temporary_file() {
    isolated(|dir| {
        let path = dir.join("data.bin");
        let other = dir.join("other");
        fs::write(&other, b"privado").unwrap();
        std::os::unix::fs::symlink(&other, &path).unwrap();
        assert!(read_optional(&path).is_err());
        assert!(replace(&path, b"nuevo").is_err());
        fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink(&other, path.with_extension("tmp")).unwrap();
        assert!(replace(&path, b"nuevo").is_err());
        assert_eq!(fs::read(other).unwrap(), b"privado");
    });
}
