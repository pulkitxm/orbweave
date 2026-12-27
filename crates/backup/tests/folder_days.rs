use orbweave_backup::retention::bundle_file_name;
use orbweave_backup::targets::{Destination, Device, DeviceFolder, Env, Os, Target, resolve};
use std::path::PathBuf;

const HOUR_MS: i64 = 3_600_000;
const DAY_MS: i64 = 24 * HOUR_MS;

struct Shelf {
    root: PathBuf,
}

impl Shelf {
    fn new(tag: &str) -> Shelf {
        let root = std::env::temp_dir().join(format!("ow-days-{tag}-{}", orbweave_sys::random_u64()));
        std::fs::create_dir_all(root.join("staging")).unwrap();
        std::fs::create_dir_all(root.join("shared")).unwrap();
        Shelf { root }
    }

    fn machine(&self, id: &str) -> DeviceFolder {
        DeviceFolder::new(self.root.join("shared"), Device { id: id.into(), os: "linux".into() })
    }

    fn back_up(&self, machine: &DeviceFolder, at_ms: i64) -> String {
        let path = self.root.join("staging").join(bundle_file_name(at_ms));
        std::fs::write(&path, format!("OWBK bundle made at {at_ms}")).unwrap();
        machine.upload(&path).unwrap()
    }

    fn file(&self, id: &str, name: &str) -> PathBuf {
        self.root.join("shared/devices").join(id).join("backups").join(name)
    }

    fn cut(&self, id: &str, name: &str, length: u64) {
        std::fs::OpenOptions::new().write(true).open(self.file(id, name)).unwrap().set_len(length).unwrap();
    }
}

impl Drop for Shelf {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn names(machine: &DeviceFolder) -> Vec<String> {
    machine.list().unwrap().into_iter().map(|bundle| bundle.name).collect()
}

#[test]
fn backups_dated_by_a_wrong_clock_never_push_out_the_real_ones() {
    let shelf = Shelf::new("clock");
    let laptop = shelf.machine("laptop-0001");
    let now = orbweave_sys::now_ms();
    for hour in 0..12 {
        shelf.back_up(&laptop, now + 400 * DAY_MS + hour * HOUR_MS);
    }
    let real = shelf.back_up(&laptop, now - HOUR_MS);
    laptop.prune(3).unwrap();
    assert!(names(&laptop).contains(&real), "the backup made after the clock was put right is kept");
    assert_eq!(laptop.latest().unwrap().unwrap().name, real);
}

#[test]
fn the_last_whole_backup_outlives_newer_damaged_ones() {
    let shelf = Shelf::new("damaged");
    let laptop = shelf.machine("laptop-0001");
    let start = orbweave_sys::now_ms().div_euclid(DAY_MS) * DAY_MS - DAY_MS;
    let made: Vec<String> = (0..4).map(|minute| shelf.back_up(&laptop, start + minute * 60_000)).collect();
    shelf.cut("laptop-0001", &made[3], 0);
    let other = shelf.back_up(&laptop, start + 4 * 60_000);
    shelf.cut("laptop-0001", &other, 9);
    let same_size = std::fs::metadata(shelf.file("laptop-0001", &made[2])).unwrap().len() as usize;
    std::fs::write(shelf.file("laptop-0001", &made[2]), vec![0u8; same_size]).unwrap();
    laptop.prune(1).unwrap();
    assert!(names(&laptop).contains(&made[1]), "the newest whole backup was removed");
    assert!(!names(&laptop).contains(&made[0]), "older backups are still thinned out");
}

#[test]
fn a_backup_that_has_not_arrived_yet_is_named_as_such() {
    let shelf = Shelf::new("late");
    let laptop = shelf.machine("laptop-0001");
    let desktop = shelf.machine("desktop-0001");
    let name = shelf.back_up(&laptop, orbweave_sys::now_ms());
    let whole = std::fs::read(shelf.file("laptop-0001", &name)).unwrap();
    let into = shelf.root.join("into");
    shelf.cut("laptop-0001", &name, 11);
    let half = desktop.download(&name, &into).unwrap_err().to_string();
    assert!(half.contains("has not arrived completely"), "{half}");
    std::fs::remove_file(shelf.file("laptop-0001", &name)).unwrap();
    let missing = desktop.download(&name, &into).unwrap_err().to_string();
    assert!(missing.contains("has not arrived"), "{missing}");
    std::fs::write(shelf.file("laptop-0001", &name), &whole).unwrap();
    assert_eq!(std::fs::read(desktop.download(&name, &into).unwrap()).unwrap(), whole);
}

#[test]
fn a_lost_list_does_not_hide_the_backups_of_another_machine() {
    let shelf = Shelf::new("index");
    let laptop = shelf.machine("laptop-0001");
    let desktop = shelf.machine("desktop-0001");
    let name = shelf.back_up(&laptop, orbweave_sys::now_ms());
    let index = shelf.file("laptop-0001", "index.json");
    for damage in [Some("[{\"name\":"), None] {
        match damage {
            Some(text) => std::fs::write(&index, text).unwrap(),
            None => std::fs::remove_file(&index).unwrap(),
        }
        let listed = desktop.list_all().unwrap();
        assert_eq!(listed.iter().map(|(id, bundle)| (id.as_str(), &bundle.name)).collect::<Vec<_>>(), [("laptop-0001", &name)]);
        assert!(desktop.download(&name, &shelf.root.join("into")).is_ok());
    }
}

#[test]
fn a_drive_that_is_not_connected_is_not_replaced_by_an_empty_folder() {
    let shelf = Shelf::new("drive");
    let gone = shelf.root.join("volumes/nas");
    let env = Env::fake(Os::Linux, shelf.root.clone());
    let error = resolve(&Target::Folder(gone.clone()), &env).err().map(|error| error.to_string()).unwrap_or_default();
    assert!(error.contains("is not there") && error.contains("connect the drive"), "{error}");
    assert!(!gone.exists());
}

#[test]
fn what_a_power_cut_left_half_copied_is_cleaned_up() {
    let shelf = Shelf::new("partial");
    let laptop = shelf.machine("laptop-0001");
    shelf.back_up(&laptop, orbweave_sys::now_ms() - HOUR_MS);
    let left = shelf.file("laptop-0001", &format!(".{}.partial", bundle_file_name(1_000)));
    std::fs::write(&left, "half").unwrap();
    shelf.back_up(&laptop, orbweave_sys::now_ms());
    assert!(!left.exists());
    assert_eq!(names(&laptop).len(), 2);
}

#[test]
fn half_written_settings_of_this_machine_are_cleaned_up_and_others_are_left_alone() {
    let shelf = Shelf::new("half-shared");
    let laptop = shelf.machine("laptop-0001");
    let file = shelf.root.join("staging/own");
    std::fs::write(&file, "whole").unwrap();
    laptop.write_shared("laptop-0001", &file).unwrap();
    let sync = shelf.root.join("shared/sync");
    let own = sync.join("laptop-0001.tmp-0123456789ab");
    let other = sync.join("desktop-0001.tmp-0123456789ab");
    std::fs::write(&own, "ha").unwrap();
    std::fs::write(&other, "ha").unwrap();
    laptop.write_shared("laptop-0001", &file).unwrap();
    assert!(!own.exists() && other.exists());
}

struct FullDisk;

impl Destination for FullDisk {
    fn describe(&self) -> String {
        "a full disk".into()
    }

    fn upload(&self, _bundle: &std::path::Path) -> orbweave_backup::Result<String> {
        Err(std::io::Error::from(std::io::ErrorKind::StorageFull).into())
    }

    fn list(&self) -> orbweave_backup::Result<Vec<orbweave_backup::targets::RemoteBundle>> {
        Ok(Vec::new())
    }

    fn download(&self, _name: &str, _into_dir: &std::path::Path) -> orbweave_backup::Result<PathBuf> {
        unreachable!()
    }

    fn remove(&self, _name: &str) -> orbweave_backup::Result<()> {
        panic!("nothing is removed when a backup did not arrive")
    }
}

#[test]
fn a_full_disk_is_named_and_the_older_backups_stay() {
    let input = orbweave_backup::contents::BackupInput { state: Some(orbweave_core::State::default()), ..Default::default() };
    let error = orbweave_backup::run_backup(&input, &FullDisk, &orbweave_backup::BackupOptions::default(), 1).unwrap_err();
    assert!(error.to_string().starts_with("there is no space left; free some space"), "{error}");

    let shelf = Shelf::new("full");
    let laptop = shelf.machine("laptop-0001");
    let kept = shelf.back_up(&laptop, HOUR_MS);
    let next = bundle_file_name(2 * HOUR_MS);
    std::fs::create_dir(shelf.file("laptop-0001", &format!(".{next}.partial"))).unwrap();
    let path = shelf.root.join("staging").join(&next);
    std::fs::write(&path, "new").unwrap();
    laptop.upload(&path).unwrap_err();
    assert_eq!(laptop.latest().unwrap().unwrap().name, kept);
    assert_eq!(names(&laptop), [kept]);
}

#[test]
fn a_backup_from_a_newer_browser_says_so_and_restores_nothing() {
    use orbweave_backup::bundle::{EntryKind, PlannedEntry, WriteOptions, write_bundle};
    let shelf = Shelf::new("newer");
    let bundle = shelf.root.join("staging").join(bundle_file_name(HOUR_MS));
    let state = serde_json::json!({ "version": 99, "spaces": [], "active_space": "" });
    let entries = [PlannedEntry::bytes("state.json", EntryKind::State, state.to_string().into_bytes())];
    write_bundle(&bundle, &entries, &WriteOptions::default()).unwrap();
    let restored = shelf.root.join("restored");
    let refused = |path: &std::path::Path| orbweave_backup::restore::restore(path, None, &restored).unwrap_err().to_string();
    assert!(refused(&bundle).contains("newer orbweave; update"), "{}", refused(&bundle));
    let mut bytes = std::fs::read(&bundle).unwrap();
    bytes[4] = 9;
    std::fs::write(&bundle, bytes).unwrap();
    assert!(refused(&bundle).contains("newer orbweave; update"), "{}", refused(&bundle));
    assert!(!restored.exists());
}
