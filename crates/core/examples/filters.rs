use std::path::Path;
use std::time::Instant;

use orbweave_core::filters;

fn main() {
    let mut out = None;
    let mut windows = cfg!(windows);
    let mut inputs = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--out" => out = args.next(),
            "--windows" => windows = true,
            _ => inputs.push(arg),
        }
    }
    if inputs.is_empty() {
        eprintln!("usage: filters [--windows] [--out <folder>] <list.txt>...");
        std::process::exit(2);
    }
    let texts: Vec<String> = inputs.iter().map(|input| std::fs::read_to_string(input).expect("read the list")).collect();
    let started = Instant::now();
    let converter = filters::Converter::matching(&texts.iter().map(String::as_str).collect::<Vec<_>>(), !windows);
    println!("exceptions of {} lists read in {:?}", texts.len(), started.elapsed());
    for (input, text) in inputs.iter().zip(&texts) {
        let started = Instant::now();
        let list = converter.convert(text);
        let took = started.elapsed();
        let name = Path::new(input).file_stem().unwrap_or_default().to_string_lossy();
        let report = &list.report;
        println!("\n{name}: {} rules, converted in {took:?}", report.total());
        println!("  {:>6} exact", report.exact);
        for (title, reasons) in [("approximate", &report.approximate), ("dropped", &report.dropped)] {
            println!("  {:>6} {title}", reasons.values().sum::<usize>());
            let mut reasons: Vec<_> = reasons.iter().collect();
            reasons.sort_by_key(|(reason, count)| (std::cmp::Reverse(**count), **reason));
            for (reason, count) in reasons {
                println!("         {count:>6} {reason}");
            }
        }
        for (kind, lists) in [("network", &list.network), ("cosmetic", &list.cosmetic)] {
            for (index, list) in lists.iter().enumerate() {
                let json = serde_json::to_string(list).expect("json");
                println!("  {kind} list {index}: {} engine rules, {} KiB", list.len(), json.len() / 1024);
                if let Some(out) = &out {
                    std::fs::write(Path::new(out).join(format!("{name}-{kind}-{index}.json")), json).expect("write");
                }
            }
        }
        let pages = &list.pages;
        println!(
            "  page scripts: {} hiding, {} scriptlets, {} replacements, {} parameters",
            pages.hiding.len(),
            pages.scripts.len(),
            pages.neutral.len(),
            pages.parameters.len()
        );
    }
}
