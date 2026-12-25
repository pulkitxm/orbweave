use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde_json::{Value, json};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proc {
    pub pid: u32,
    pub ppid: u32,
    pub name: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Usage {
    pub footprint: u64,
    pub resident: u64,
    pub cpu_ns: u64,
    pub wakeups: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub pid: u32,
    pub name: String,
    pub kind: &'static str,
    pub by_ppid: bool,
    pub by_responsible: bool,
}

#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::{c_char, c_void};
    use std::sync::OnceLock;

    use super::{Proc, Usage};

    unsafe extern "C" {
        fn proc_listallpids(buffer: *mut c_void, size: i32) -> i32;
        fn proc_name(pid: i32, buffer: *mut c_void, size: u32) -> i32;
        fn proc_pid_rusage(pid: i32, flavor: i32, buffer: *mut c_void) -> i32;
        fn mach_timebase_info(info: *mut [u32; 2]) -> i32;
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
        fn getloadavg(loads: *mut f64, count: i32) -> i32;
        fn mach_host_self() -> u32;
        fn host_statistics(host: u32, flavor: i32, info: *mut u32, count: *mut u32) -> i32;
    }

    const RUSAGE_INFO_V0: i32 = 0;
    const HOST_CPU_LOAD_INFO: i32 = 3;

    pub fn pids() -> Vec<u32> {
        let count = unsafe { proc_listallpids(std::ptr::null_mut(), 0) };
        if count <= 0 {
            return Vec::new();
        }
        let mut buffer = vec![0i32; count as usize + 256];
        let bytes = (buffer.len() * 4) as i32;
        let found = unsafe { proc_listallpids(buffer.as_mut_ptr().cast(), bytes) };
        buffer.truncate(found.max(0) as usize);
        buffer.into_iter().filter(|pid| *pid > 0).map(|pid| pid as u32).collect()
    }

    pub fn name(pid: u32) -> Option<String> {
        let mut buffer = [0u8; 256];
        let written = unsafe { proc_name(pid as i32, buffer.as_mut_ptr().cast(), buffer.len() as u32) };
        (written > 0).then(|| String::from_utf8_lossy(&buffer[..written as usize]).into_owned())
    }

    pub fn processes() -> Vec<Proc> {
        pids()
            .into_iter()
            .filter_map(|pid| {
                let info = orbweave_sys::process::bsd_info(pid)?;
                let name = name(pid).unwrap_or(info.comm);
                Some(Proc { pid, ppid: info.ppid, name })
            })
            .collect()
    }

    fn timebase() -> (u64, u64) {
        static BASE: OnceLock<(u64, u64)> = OnceLock::new();
        *BASE.get_or_init(|| {
            let mut info = [0u32; 2];
            if unsafe { mach_timebase_info(&mut info) } != 0 || info[1] == 0 {
                return (1, 1);
            }
            (u64::from(info[0]), u64::from(info[1]))
        })
    }

    pub fn usage(pid: u32) -> Option<Usage> {
        let mut buffer = [0u64; 64];
        if unsafe { proc_pid_rusage(pid as i32, RUSAGE_INFO_V0, buffer.as_mut_ptr().cast()) } != 0 {
            return None;
        }
        let (numer, denom) = timebase();
        let ticks = buffer[2].saturating_add(buffer[3]);
        let cpu_ns = (u128::from(ticks) * u128::from(numer) / u128::from(denom)) as u64;
        Some(Usage { footprint: buffer[9], resident: buffer[8], cpu_ns, wakeups: buffer[4].saturating_add(buffer[5]) })
    }

    type Responsible = unsafe extern "C" fn(i32) -> i32;

    fn responsible_fn() -> Option<Responsible> {
        static FUNCTION: OnceLock<Option<usize>> = OnceLock::new();
        let address = *FUNCTION.get_or_init(|| {
            let default_handle = -2isize as *mut c_void;
            let symbol = unsafe { dlsym(default_handle, c"responsibility_get_pid_responsible_for_pid".as_ptr()) };
            (!symbol.is_null()).then_some(symbol as usize)
        });
        address.map(|address| unsafe { std::mem::transmute::<usize, Responsible>(address) })
    }

    pub fn responsible(pid: u32) -> Option<u32> {
        let function = responsible_fn()?;
        let owner = unsafe { function(pid as i32) };
        (owner > 0).then_some(owner as u32)
    }

    pub fn load_average() -> Option<[f64; 3]> {
        let mut loads = [0.0f64; 3];
        (unsafe { getloadavg(loads.as_mut_ptr(), 3) } == 3).then_some(loads)
    }

    pub fn cpu_ticks() -> Option<[u64; 4]> {
        let mut info = [0u32; 4];
        let mut count = 4u32;
        if unsafe { host_statistics(mach_host_self(), HOST_CPU_LOAD_INFO, info.as_mut_ptr(), &mut count) } != 0 {
            return None;
        }
        Some(info.map(u64::from))
    }
}

#[cfg(target_os = "macos")]
pub use mac::{cpu_ticks, load_average, processes, responsible, usage};

#[cfg(not(target_os = "macos"))]
pub fn processes() -> Vec<Proc> {
    Vec::new()
}

#[cfg(not(target_os = "macos"))]
pub fn usage(_pid: u32) -> Option<Usage> {
    None
}

#[cfg(not(target_os = "macos"))]
pub fn responsible(_pid: u32) -> Option<u32> {
    None
}

#[cfg(not(target_os = "macos"))]
pub fn load_average() -> Option<[f64; 3]> {
    None
}

#[cfg(not(target_os = "macos"))]
pub fn cpu_ticks() -> Option<[u64; 4]> {
    None
}

pub fn idle_pct(before: [u64; 4], after: [u64; 4]) -> Option<f64> {
    let delta: Vec<u64> = before.iter().zip(after.iter()).map(|(b, a)| a.saturating_sub(*b)).collect();
    let total: u64 = delta.iter().sum();
    (total > 0).then(|| delta[2] as f64 * 100.0 / total as f64)
}

pub fn kind(name: &str, root: bool) -> &'static str {
    if root {
        return "main";
    }
    if name.contains("WebContent") {
        "webcontent"
    } else if name.contains("WebKit.Networking") {
        "networking"
    } else if name.contains("WebKit.GPU") {
        "gpu"
    } else if name.contains("(Renderer)") {
        "renderer"
    } else if name.contains("(GPU)") {
        "gpu"
    } else if name.contains("(Plugin)") {
        "plugin"
    } else if name.contains("crashpad") {
        "crashpad"
    } else if name.contains("Helper") {
        "utility"
    } else if name == "orbweave" {
        "orbweave"
    } else {
        "other"
    }
}

pub fn descendants(root: u32, procs: &[Proc]) -> BTreeSet<u32> {
    let mut found = BTreeSet::new();
    let mut queue = VecDeque::from([root]);
    while let Some(parent) = queue.pop_front() {
        for child in procs.iter().filter(|p| p.ppid == parent && p.pid != parent) {
            if found.insert(child.pid) {
                queue.push_back(child.pid);
            }
        }
    }
    found
}

pub fn tree(root: u32, procs: &[Proc], responsible: impl Fn(u32) -> Option<u32>) -> Vec<Member> {
    let by_ppid = descendants(root, procs);
    let mut members = Vec::new();
    for proc in procs {
        let is_root = proc.pid == root;
        let child = by_ppid.contains(&proc.pid);
        let owned = !is_root && responsible(proc.pid) == Some(root);
        if is_root || child || owned {
            members.push(Member {
                pid: proc.pid,
                name: proc.name.clone(),
                kind: kind(&proc.name, is_root),
                by_ppid: child,
                by_responsible: owned,
            });
        }
    }
    members
}

pub fn live_tree(root: u32) -> Vec<Member> {
    tree(root, &processes(), responsible)
}

pub fn webkit_helpers(procs: &[Proc]) -> BTreeSet<u32> {
    procs.iter().filter(|p| p.name.starts_with("com.apple.WebKit.")).map(|p| p.pid).collect()
}

pub fn attribution(before: &BTreeSet<u32>, after: &BTreeSet<u32>, members: &[Member]) -> Value {
    let new: BTreeSet<u32> = after.difference(before).copied().collect();
    let tree: BTreeSet<u32> = members.iter().filter(|m| m.name.starts_with("com.apple.WebKit.")).map(|m| m.pid).collect();
    let responsible = members.iter().filter(|m| m.by_responsible).count();
    json!({
        "tree_webkit_helpers": tree.len(),
        "by_responsible_pid": responsible,
        "new_webkit_helpers": new.len(),
        "new_not_in_tree": new.difference(&tree).count(),
        "tree_not_new": tree.difference(&new).count(),
        "agree": new == tree,
    })
}

#[derive(Debug, Clone, Default)]
pub struct TreeSample {
    pub t_ns: u64,
    pub per_pid: BTreeMap<u32, (&'static str, Usage)>,
    pub names: BTreeMap<u32, String>,
}

impl TreeSample {
    pub fn take(members: &[Member]) -> TreeSample {
        let mut per_pid = BTreeMap::new();
        let mut names = BTreeMap::new();
        for member in members {
            if let Some(usage) = usage(member.pid) {
                per_pid.insert(member.pid, (member.kind, usage));
                names.insert(member.pid, member.name.clone());
            }
        }
        TreeSample { t_ns: orbweave_sys::time::monotonic_ns(), per_pid, names }
    }

    pub fn footprint(&self) -> u64 {
        self.per_pid.values().map(|(_, u)| u.footprint).sum()
    }

    pub fn resident(&self) -> u64 {
        self.per_pid.values().map(|(_, u)| u.resident).sum()
    }

    pub fn footprint_of(&self, wanted: &str) -> u64 {
        self.per_pid.values().filter(|(kind, _)| *kind == wanted).map(|(_, u)| u.footprint).sum()
    }

    pub fn count(&self) -> usize {
        self.per_pid.len()
    }

    pub fn breakdown(&self) -> Value {
        let mut kinds: BTreeMap<&str, (u64, u64, BTreeSet<String>)> = BTreeMap::new();
        for (pid, (kind, usage)) in &self.per_pid {
            let entry = kinds.entry(kind).or_default();
            entry.0 += 1;
            entry.1 += usage.footprint;
            if let Some(name) = self.names.get(pid) {
                entry.2.insert(name.clone());
            }
        }
        Value::Array(
            kinds
                .into_iter()
                .map(|(kind, (count, bytes, names))| json!({ "pid_kind": kind, "count": count, "footprint_bytes": bytes, "names": names }))
                .collect(),
        )
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Activity {
    pub cpu_ns: u64,
    pub wakeups: u64,
    pub wall_ns: u64,
}

impl Activity {
    pub fn cpu_pct(&self) -> f64 {
        if self.wall_ns == 0 { 0.0 } else { self.cpu_ns as f64 * 100.0 / self.wall_ns as f64 }
    }

    pub fn wakeups_per_s(&self) -> f64 {
        if self.wall_ns == 0 { 0.0 } else { self.wakeups as f64 * 1e9 / self.wall_ns as f64 }
    }
}

pub fn activity(first: &TreeSample, last: &TreeSample, filter: impl Fn(&str) -> bool) -> Activity {
    let mut total = Activity { wall_ns: last.t_ns.saturating_sub(first.t_ns), ..Activity::default() };
    for (pid, (kind, end)) in &last.per_pid {
        if !filter(kind) {
            continue;
        }
        let start = first.per_pid.get(pid).map(|(_, u)| *u).unwrap_or_default();
        total.cpu_ns += end.cpu_ns.saturating_sub(start.cpu_ns);
        total.wakeups += end.wakeups.saturating_sub(start.wakeups);
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(pid: u32, ppid: u32, name: &str) -> Proc {
        Proc { pid, ppid, name: name.into() }
    }

    #[test]
    fn helpers_are_classified_by_name() {
        assert_eq!(kind("com.apple.WebKit.WebContent", false), "webcontent");
        assert_eq!(kind("com.apple.WebKit.Networking", false), "networking");
        assert_eq!(kind("com.apple.WebKit.GPU", false), "gpu");
        assert_eq!(kind("Google Chrome Helper (Renderer)", false), "renderer");
        assert_eq!(kind("Google Chrome Helper (GPU)", false), "gpu");
        assert_eq!(kind("Google Chrome Helper", false), "utility");
        assert_eq!(kind("chrome_crashpad_handler", false), "crashpad");
        assert_eq!(kind("Google Chrome", true), "main");
    }

    #[test]
    fn the_tree_joins_children_and_responsible_xpc_helpers() {
        let procs = vec![
            p(1, 0, "launchd"),
            p(10, 1, "orbweave"),
            p(11, 1, "com.apple.WebKit.WebContent"),
            p(12, 1, "com.apple.WebKit.Networking"),
            p(13, 1, "com.apple.WebKit.WebContent"),
            p(20, 10, "orbweave"),
            p(21, 20, "child"),
        ];
        let members = tree(10, &procs, |pid| match pid {
            11 | 12 => Some(10),
            13 => Some(99),
            other => Some(other),
        });
        let pids: Vec<u32> = members.iter().map(|m| m.pid).collect();
        assert_eq!(pids, vec![10, 11, 12, 20, 21]);
        assert_eq!(members[0].kind, "main");
        assert!(members[1].by_responsible && !members[1].by_ppid);
        assert!(members[3].by_ppid);
    }

    #[test]
    fn activity_counts_new_processes_from_zero_and_drops_gone_ones() {
        let usage = |cpu_ns, wakeups| Usage { cpu_ns, wakeups, ..Usage::default() };
        let first = TreeSample {
            t_ns: 0,
            per_pid: BTreeMap::from([(1, ("main", usage(100, 10))), (2, ("webcontent", usage(50, 5)))]),
            names: BTreeMap::new(),
        };
        let last = TreeSample {
            t_ns: 2_000_000_000,
            per_pid: BTreeMap::from([(1, ("main", usage(300, 14))), (3, ("webcontent", usage(40, 2)))]),
            names: BTreeMap::new(),
        };
        let all = activity(&first, &last, |_| true);
        assert_eq!(all, Activity { cpu_ns: 240, wakeups: 6, wall_ns: 2_000_000_000 });
        assert!((all.wakeups_per_s() - 3.0).abs() < 1e-9);
        let main = activity(&first, &last, |kind| kind == "main");
        assert_eq!(main.cpu_ns, 200);
    }

    #[test]
    fn the_process_set_diff_is_compared_with_the_tree() {
        let member = |pid, name: &str| Member { pid, name: name.into(), kind: "webcontent", by_ppid: false, by_responsible: true };
        let before = BTreeSet::from([1, 2]);
        let after = BTreeSet::from([1, 2, 5, 6]);
        let value = attribution(&before, &after, &[member(5, "com.apple.WebKit.WebContent"), member(6, "com.apple.WebKit.GPU")]);
        assert_eq!(value["agree"], true);
        let value = attribution(&before, &after, &[member(5, "com.apple.WebKit.WebContent")]);
        assert_eq!(value["agree"], false);
        assert_eq!(value["new_not_in_tree"], 1);
    }

    #[test]
    fn idle_share_comes_from_tick_deltas() {
        assert_eq!(idle_pct([10, 10, 80, 0], [20, 20, 160, 0]), Some(80.0));
        assert_eq!(idle_pct([1, 1, 1, 1], [1, 1, 1, 1]), None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn this_process_can_be_measured() {
        let me = std::process::id();
        let before = usage(me).expect("own usage");
        let start = std::time::Instant::now();
        let mut x = 0u64;
        while start.elapsed() < std::time::Duration::from_millis(60) {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1);
        }
        assert!(x != 7);
        let after = usage(me).expect("own usage");
        let spent = after.cpu_ns - before.cpu_ns;
        assert!(spent > 20_000_000 && spent < 2_000_000_000, "{spent}");
        assert!(after.footprint > 0);
        assert!(processes().iter().any(|p| p.pid == me));
        assert!(load_average().is_some());
        assert!(cpu_ticks().is_some());
    }
}
