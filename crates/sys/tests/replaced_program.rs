#![cfg(target_os = "linux")]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const PROGRAM: &str = "ORBWEAVE_TEST_REPLACED_PROGRAM";

fn replace(program: &Path) {
    let next = program.with_extension("new");
    std::fs::write(&next, "the next version").expect("the next version");
    std::fs::rename(next, program).expect("the swap");
}

#[test]
fn a_program_replaced_while_it_runs_names_its_successor() {
    if let Some(program) = std::env::var_os(PROGRAM).map(PathBuf::from) {
        assert_eq!(orbweave_sys::paths::current_exe().expect("the program"), program);
        replace(&program);
        assert_eq!(std::env::current_exe().expect("the old name"), PathBuf::from(format!("{} (deleted)", program.display())));
        assert_eq!(orbweave_sys::paths::current_exe().expect("the program"), program);
        return;
    }
    let folder = std::env::temp_dir().join(format!("ow-replaced-{}", orbweave_sys::random_u64()));
    std::fs::create_dir_all(&folder).expect("a folder");
    for name in ["orbweave", "orbweave (deleted)"] {
        let program = std::fs::canonicalize(&folder).expect("a real folder").join(name);
        std::fs::copy(std::env::current_exe().expect("this test"), &program).expect("a copy");
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).expect("executable");
        let run = Command::new(&program).env(PROGRAM, &program).arg("--nocapture").output().expect("the copy runs");
        assert!(run.status.success(), "{name}: {}{}", String::from_utf8_lossy(&run.stdout), String::from_utf8_lossy(&run.stderr));
    }
    std::fs::remove_dir_all(folder).expect("cleaned");
}
