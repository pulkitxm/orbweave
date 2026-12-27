use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde_json::{Value, json};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
mod unsupported;

#[cfg(target_os = "linux")]
pub use linux::{claimed, cpu_ticks, handles, load_average, memory, processes, running, usage};
#[cfg(target_os = "macos")]
pub use mac::{claimed, cpu_ticks, handles, load_average, memory, processes, running, usage};
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub use unsupported::{claimed, cpu_ticks, handles, load_average, memory, processes, running, usage};

pub const MARK_ENV: &str = "ORBWEAVE_BENCH_MARK";
pub const MEMORY_MEASURE: &str = if cfg!(target_os = "macos") { "phys_footprint" } else { "PSS" };

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proc {
    pub pid: u32,
    pub ppid: u32,
    pub name: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Usage {
    pub resident: u64,
    pub cpu_ns: u64,
    pub wakeups: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub pid: u32,
    pub name: String,
    pub kind: &'static str,
}

pub fn idle_pct(before: [u64; 4], after: [u64; 4]) -> Option<f64> {
    let delta: Vec<u64> = before.iter().zip(after.iter()).map(|(b, a)| a.saturating_sub(*b)).collect();
    let total: u64 = delta.iter().sum();
    (total > 0).then(|| delta[2] as f64 * 100.0 / total as f64)
}

pub fn kind(name: &str, root: bool) -> &'static str {
    const KINDS: [(&str, &str); 24] = [
        ("WebContent", "webcontent"),
        ("WebKitWebProces", "webcontent"),
        ("WebKit.Networking", "networking"),
        ("WebKitNetworkPr", "networking"),
        ("WebKit.GPU", "gpu"),
        ("WebKitGPUProces", "gpu"),
        ("bwrap", "sandbox"),
        ("xdg-dbus-proxy", "sandbox"),
        ("(Renderer)", "webcontent"),
        ("(renderer)", "webcontent"),
        ("(GPU)", "gpu"),
        ("(gpu-process)", "gpu"),
        ("(Plugin)", "plugin"),
        ("(zygote)", "zygote"),
        ("(utility)", "utility"),
        ("crash", "crash_handler"),
        ("Isolated Web", "webcontent"),
        ("Web Content", "webcontent"),
        ("Privileged Cont", "webcontent"),
        ("WebExtensions", "webcontent"),
        ("Helper", "utility"),
        ("Utility Process", "utility"),
        ("Socket Process", "networking"),
        ("orbweave", "orbweave"),
    ];
    if root {
        return "main";
    }
    KINDS.iter().find(|(part, _)| name.contains(part)).map_or("other", |(_, kind)| kind)
}

pub fn members(root: u32, procs: &[Proc], claimed: impl Fn(u32) -> bool) -> Vec<Member> {
    let mut found: BTreeSet<u32> = procs.iter().map(|p| p.pid).filter(|pid| *pid == root || claimed(*pid)).collect();
    let mut queue: VecDeque<u32> = found.iter().copied().collect();
    while let Some(parent) = queue.pop_front() {
        for child in procs.iter().filter(|p| p.ppid == parent) {
            if found.insert(child.pid) {
                queue.push_back(child.pid);
            }
        }
    }
    procs
        .iter()
        .filter(|p| found.contains(&p.pid))
        .map(|p| Member { pid: p.pid, name: p.name.clone(), kind: kind(&p.name, p.pid == root) })
        .collect()
}

pub fn live_members(root: u32, mark: &str) -> Vec<Member> {
    members(root, &processes(), |pid| claimed(pid, root, mark))
}

fn is_webkit_helper(name: &str) -> bool {
    name.starts_with("com.apple.WebKit.") || name.starts_with("WebKit")
}

pub fn webkit_helpers(procs: &[Proc]) -> BTreeSet<u32> {
    procs.iter().filter(|p| is_webkit_helper(&p.name)).map(|p| p.pid).collect()
}

pub fn attribution(before: &BTreeSet<u32>, after: &BTreeSet<u32>, members: &[Member]) -> Value {
    let new: BTreeSet<u32> = after.difference(before).copied().collect();
    let tree: BTreeSet<u32> = members.iter().filter(|m| is_webkit_helper(&m.name)).map(|m| m.pid).collect();
    json!({
        "tree_webkit_helpers": tree.len(),
        "new_webkit_helpers": new.len(),
        "new_not_in_tree": new.difference(&tree).count(),
        "tree_not_new": tree.difference(&new).count(),
        "agree": new == tree,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reading {
    pub kind: &'static str,
    pub name: String,
    pub usage: Usage,
    pub memory: Option<u64>,
}

#[derive(Debug, Clone, Default)]
pub struct TreeSample {
    pub t_ns: u64,
    pub per_pid: BTreeMap<u32, Reading>,
    pub unreadable: Vec<String>,
}

impl TreeSample {
    pub fn cpu(members: &[Member]) -> TreeSample {
        TreeSample::take(members, false)
    }

    pub fn full(members: &[Member]) -> TreeSample {
        TreeSample::take(members, true)
    }

    fn take(members: &[Member], with_memory: bool) -> TreeSample {
        let mut sample = TreeSample { t_ns: orbweave_sys::clock::monotonic_ns(), ..TreeSample::default() };
        for member in members {
            let usage = usage(member.pid);
            let memory = if with_memory { memory(member.pid) } else { None };
            match usage {
                Some(usage) if memory.is_some() || !with_memory => {
                    sample.per_pid.insert(member.pid, Reading { kind: member.kind, name: member.name.clone(), usage, memory });
                }
                _ if running(member.pid) => sample.unreadable.push(member.name.clone()),
                _ => {}
            }
        }
        sample
    }

    pub fn memory(&self) -> Option<u64> {
        self.memory_where(|_| true)
    }

    pub fn memory_of(&self, wanted: &str) -> Option<u64> {
        self.memory_where(|kind| kind == wanted)
    }

    pub fn memory_each(&self, wanted: &str) -> Option<u64> {
        let total = self.memory_of(wanted)?;
        Some(total / self.per_pid.values().filter(|r| r.kind == wanted).count() as u64)
    }

    fn memory_where(&self, wanted: impl Fn(&str) -> bool) -> Option<u64> {
        if !self.unreadable.is_empty() {
            return None;
        }
        let mut values = self.per_pid.values().filter(|r| wanted(r.kind)).peekable();
        values.peek()?;
        values.map(|r| r.memory).sum()
    }

    pub fn resident(&self) -> Option<u64> {
        (self.unreadable.is_empty() && !self.per_pid.is_empty()).then(|| self.per_pid.values().map(|r| r.usage.resident).sum())
    }

    pub fn cpu_ns(&self) -> Option<u64> {
        (self.unreadable.is_empty() && !self.per_pid.is_empty()).then(|| self.per_pid.values().map(|r| r.usage.cpu_ns).sum())
    }

    pub fn count(&self) -> usize {
        self.per_pid.len() + self.unreadable.len()
    }

    pub fn breakdown(&self) -> Value {
        let mut kinds: BTreeMap<&str, Vec<&Reading>> = BTreeMap::new();
        for reading in self.per_pid.values() {
            kinds.entry(reading.kind).or_default().push(reading);
        }
        Value::Array(
            kinds
                .into_iter()
                .map(|(kind, readings)| {
                    let names: BTreeSet<&str> = readings.iter().map(|r| r.name.as_str()).collect();
                    let bytes: Option<u64> = readings.iter().map(|r| r.memory).sum();
                    json!({ "kind": kind, "count": readings.len(), "memory_bytes": bytes, "names": names })
                })
                .collect(),
        )
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Activity {
    pub cpu_ns: u64,
    pub wakeups: Option<u64>,
    pub wall_ns: u64,
}

impl Activity {
    pub fn cpu_pct(&self) -> Option<f64> {
        (self.wall_ns > 0).then_some(self.cpu_ns as f64 * 100.0 / self.wall_ns as f64)
    }

    pub fn wakeups_per_s(&self) -> Option<f64> {
        self.wakeups.filter(|_| self.wall_ns > 0).map(|count| count as f64 * 1e9 / self.wall_ns as f64)
    }
}

pub fn activity(samples: &[TreeSample], filter: impl Fn(&str) -> bool) -> Activity {
    let mut total = Activity { wakeups: Some(0), ..Activity::default() };
    for pair in samples.windows(2) {
        total.wall_ns += pair[1].t_ns.saturating_sub(pair[0].t_ns);
        for (pid, end) in pair[1].per_pid.iter().filter(|(_, r)| filter(r.kind)) {
            let start = pair[0].per_pid.get(pid).map(|r| r.usage).unwrap_or_default();
            total.cpu_ns += end.usage.cpu_ns.saturating_sub(start.cpu_ns);
            total.wakeups = total.wakeups.zip(end.usage.wakeups).map(|(sum, now)| sum + now.saturating_sub(start.wakeups.unwrap_or(0)));
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(pid: u32, ppid: u32, name: &str) -> Proc {
        Proc { pid, ppid, name: name.into() }
    }

    fn reading(kind: &'static str, cpu_ns: u64, wakeups: Option<u64>, memory: Option<u64>) -> Reading {
        Reading { kind, name: kind.into(), usage: Usage { cpu_ns, wakeups, resident: 1 }, memory }
    }

    fn sample(t_ns: u64, readings: Vec<(u32, Reading)>) -> TreeSample {
        TreeSample { t_ns, per_pid: readings.into_iter().collect(), unreadable: Vec::new() }
    }

    #[test]
    fn helpers_are_classified_by_name() {
        for (name, expected) in [
            ("com.apple.WebKit.WebContent", "webcontent"),
            ("com.apple.WebKit.Networking", "networking"),
            ("com.apple.WebKit.GPU", "gpu"),
            ("WebKitWebProces", "webcontent"),
            ("WebKitNetworkPr", "networking"),
            ("bwrap", "sandbox"),
            ("Google Chrome Helper (Renderer)", "webcontent"),
            ("Google Chrome Helper", "utility"),
            ("chrome (renderer)", "webcontent"),
            ("chrome (gpu-process)", "gpu"),
            ("chrome_crashpad", "crash_handler"),
            ("Isolated Web Co", "webcontent"),
            ("forkserver", "other"),
        ] {
            assert_eq!(kind(name, false), expected, "{name}");
        }
        assert_eq!(kind("Google Chrome", true), "main");
    }

    #[test]
    fn the_tree_joins_children_and_claimed_processes_with_their_children() {
        let procs = vec![
            p(1, 0, "init"),
            p(10, 1, "orbweave"),
            p(11, 1, "WebKitWebProces"),
            p(13, 1, "WebKitWebProces"),
            p(20, 10, "bwrap"),
            p(21, 20, "xdg-dbus-proxy"),
            p(30, 11, "child"),
        ];
        let found = members(10, &procs, |pid| pid == 11);
        assert_eq!(found.iter().map(|m| m.pid).collect::<Vec<_>>(), vec![10, 11, 20, 21, 30]);
        assert_eq!(found[0].kind, "main");
    }

    #[test]
    fn activity_adds_up_processes_that_come_and_go() {
        let samples = [
            sample(0, vec![(1, reading("main", 100, Some(10), None)), (2, reading("webcontent", 50, Some(5), None))]),
            sample(1_000_000_000, vec![(1, reading("main", 200, Some(12), None)), (2, reading("webcontent", 80, Some(6), None))]),
            sample(2_000_000_000, vec![(1, reading("main", 300, Some(14), None)), (3, reading("webcontent", 40, Some(2), None))]),
        ];
        let all = activity(&samples, |_| true);
        assert_eq!(all, Activity { cpu_ns: 270, wakeups: Some(7), wall_ns: 2_000_000_000 });
        assert_eq!(all.wakeups_per_s(), Some(3.5));
        assert_eq!(activity(&samples, |kind| kind == "main").cpu_ns, 200);
        assert_eq!(activity(&samples[..1], |_| true).cpu_pct(), None);
    }

    #[test]
    fn wakeups_are_absent_where_the_os_does_not_report_them() {
        let samples = [sample(0, vec![(1, reading("main", 0, None, None))]), sample(1_000, vec![(1, reading("main", 500, None, None))])];
        let total = activity(&samples, |_| true);
        assert_eq!(total.wakeups_per_s(), None);
        assert_eq!(total.cpu_pct(), Some(50.0));
    }

    #[test]
    fn a_tree_with_an_unreadable_process_has_no_memory_figure() {
        let mut tree = sample(0, vec![(1, reading("main", 1, None, Some(100))), (2, reading("gpu", 1, None, Some(50)))]);
        assert_eq!(tree.memory(), Some(150));
        assert_eq!(tree.memory_of("main"), Some(100));
        assert_eq!(tree.memory_of("zygote"), None);
        assert_eq!(tree.memory_each("zygote"), None);
        tree.per_pid.insert(3, reading("gpu", 1, None, Some(30)));
        assert_eq!((tree.memory_of("gpu"), tree.memory_each("gpu")), (Some(80), Some(40)));
        tree.per_pid.remove(&3);
        tree.unreadable.push("chrome (renderer)".into());
        assert_eq!((tree.memory(), tree.resident(), tree.cpu_ns()), (None, None, None));
        assert_eq!(tree.count(), 3);
        assert_eq!(TreeSample::default().memory(), None);
    }

    #[test]
    fn the_process_set_diff_is_compared_with_the_tree() {
        let member = |pid, name: &str| Member { pid, name: name.into(), kind: "webcontent" };
        let before = BTreeSet::from([1, 2]);
        let after = BTreeSet::from([1, 2, 5, 6]);
        let value = attribution(&before, &after, &[member(5, "WebKitWebProces"), member(6, "com.apple.WebKit.GPU"), member(9, "bwrap")]);
        assert_eq!(value["agree"], true);
        let value = attribution(&before, &after, &[member(5, "WebKitWebProces")]);
        assert_eq!(value["agree"], false);
        assert_eq!(value["new_not_in_tree"], 1);
    }

    #[test]
    fn idle_share_comes_from_tick_deltas() {
        assert_eq!(idle_pct([10, 10, 80, 0], [20, 20, 160, 0]), Some(80.0));
        assert_eq!(idle_pct([1, 1, 1, 1], [1, 1, 1, 1]), None);
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn this_process_can_be_measured() {
        let me = std::process::id();
        let before = usage(me).expect("own usage");
        let start = std::time::Instant::now();
        let mut x = 0u64;
        while start.elapsed() < std::time::Duration::from_millis(120) {
            x = std::hint::black_box(x.wrapping_mul(6364136223846793005).wrapping_add(1));
        }
        let after = usage(me).expect("own usage");
        assert!(after.cpu_ns > before.cpu_ns);
        assert!(memory(me).is_some_and(|bytes| bytes > 0));
        assert!(running(me));
        assert!(processes().iter().any(|p| p.pid == me));
        assert!(load_average().is_some());
        assert!(cpu_ticks().is_some());
    }
}
