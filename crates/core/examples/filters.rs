use std::path::Path;
use std::time::Instant;

use orbweave_core::filters;

fn main() {
    let mut out = None;
    let mut inputs = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--out" { out = args.next() } else { inputs.push(arg) }
    }
    if inputs.is_empty() {
        eprintln!("usage: filters [--out <folder>] <list.txt>...");
        std::process::exit(2);
    }
    for input in &inputs {
        let text = std::fs::read_to_string(input).expect("read the list");
        let name = Path::new(input).file_stem().unwrap_or_default().to_string_lossy();
        let started = Instant::now();
        let converted = filters::convert(&text);
        let took = started.elapsed();
        println!(
            "{name}: {} rules, {} applied, {} dropped, converted in {took:?}",
            converted.total,
            converted.converted(),
            converted.skipped
        );
        for (kind, lists) in [("network", converted.network_lists()), ("cosmetic", converted.cosmetic_lists())] {
            for (index, list) in lists.iter().enumerate() {
                let json = serde_json::to_string(list).expect("json");
                println!("  {kind} list {index}: {} engine rules, {} KiB", list.len(), json.len() / 1024);
                if let Some(out) = &out {
                    std::fs::write(Path::new(out).join(format!("{name}-{kind}-{index}.json")), json).expect("write");
                }
            }
        }
    }
}
