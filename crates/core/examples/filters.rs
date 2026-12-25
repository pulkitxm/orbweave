fn main() {
    let mut args = std::env::args().skip(1);
    let (Some(input), Some(out)) = (args.next(), args.next()) else {
        eprintln!("usage: filters <list.txt> <out-prefix>");
        std::process::exit(2);
    };
    let text = std::fs::read_to_string(&input).expect("read the list");
    let converted = orbweave_core::filters::convert(&text);
    println!("rules {} converted {} skipped {}", converted.total, converted.converted(), converted.skipped);
    for (index, list) in converted.network_lists().iter().enumerate() {
        std::fs::write(format!("{out}-network-{index}.json"), serde_json::to_string(list).expect("json")).expect("write");
        println!("network list {index}: {} rules", list.len());
    }
    for (index, list) in converted.cosmetic_lists().iter().enumerate() {
        std::fs::write(format!("{out}-cosmetic-{index}.json"), serde_json::to_string(list).expect("json")).expect("write");
        println!("cosmetic list {index}: {} rules", list.len());
    }
}
