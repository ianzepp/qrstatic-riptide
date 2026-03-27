fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(|s| s.as_str()) {
        Some("encode") => {
            eprintln!("encode: not yet implemented");
            std::process::exit(1);
        }
        Some("decode") => {
            eprintln!("decode: not yet implemented");
            std::process::exit(1);
        }
        _ => {
            println!("Usage: qrstatic <encode|decode> [options]");
            println!();
            println!("Commands:");
            println!("  encode    Encode a message into noise frames");
            println!("  decode    Decode noise frames back to a message");
        }
    }
}
