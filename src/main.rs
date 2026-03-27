use qrstatic::codec;
use qrstatic::qr;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(|s| s.as_str()) {
        Some("encode") => cmd_encode(&args[2..]),
        Some("decode") => cmd_decode(&args[2..]),
        Some("codecs") => cmd_list_codecs(),
        _ => print_usage(),
    }
}

// ─── encode subcommand ────────────────────────────────────────────────────────

fn cmd_encode(args: &[String]) {
    let codec_name = parse_flag(args, "--codec").unwrap_or("xor");
    let frames_str = parse_flag(args, "--frames").unwrap_or("10");
    let key_str = parse_flag(args, "--key").unwrap_or("default");

    let frame_count: u32 = match frames_str.parse() {
        Ok(n) if n > 0 => n,
        _ => {
            eprintln!("error: --frames must be a positive integer");
            std::process::exit(1);
        }
    };

    // Message is the last positional argument (not preceded by a flag value).
    let message = positional_arg(args).unwrap_or_else(|| {
        eprintln!("error: message argument required");
        std::process::exit(1);
    });

    let codec = codec::codec_by_name(codec_name).unwrap_or_else(|| {
        eprintln!("error: unknown codec '{}'. Run 'qrstatic codecs' for a list.", codec_name);
        std::process::exit(1);
    });

    // QR-encode the message
    let qr_matrix = qr::matrix::encode(message.as_bytes(), qr::version::Ecl::H)
        .unwrap_or_else(|e| {
            eprintln!("error: QR encode failed: {}", e);
            std::process::exit(1);
        });

    // Codec-encode into frames
    let frames = codec.encode(&qr_matrix, key_str.as_bytes(), frame_count);

    // Output as JSON: array of 2-D arrays
    print!("[");
    for (fi, frame) in frames.iter().enumerate() {
        if fi > 0 {
            print!(",");
        }
        print!("[");
        for (ri, row) in frame.data().iter().enumerate() {
            if ri > 0 {
                print!(",");
            }
            print!("[");
            for (ci, &val) in row.iter().enumerate() {
                if ci > 0 {
                    print!(",");
                }
                print!("{}", val);
            }
            print!("]");
        }
        print!("]");
    }
    println!("]");
}

// ─── decode subcommand ────────────────────────────────────────────────────────

fn cmd_decode(args: &[String]) {
    let codec_name = parse_flag(args, "--codec").unwrap_or("xor");
    let key_str = parse_flag(args, "--key").unwrap_or("default");

    let codec = codec::codec_by_name(codec_name).unwrap_or_else(|| {
        eprintln!("error: unknown codec '{}'. Run 'qrstatic codecs' for a list.", codec_name);
        std::process::exit(1);
    });

    // Read JSON from stdin
    let input = {
        use std::io::Read;
        let mut buf = String::new();
        std::io::stdin().read_to_string(&mut buf).unwrap_or_else(|e| {
            eprintln!("error: failed to read stdin: {}", e);
            std::process::exit(1);
        });
        buf
    };

    let frames = parse_frames_json(&input).unwrap_or_else(|e| {
        eprintln!("error: failed to parse frames JSON: {}", e);
        std::process::exit(1);
    });

    let decoded_qr = codec.decode(&frames, key_str.as_bytes()).unwrap_or_else(|e| {
        eprintln!("error: codec decode failed: {}", e);
        std::process::exit(1);
    });

    let message = qr::decode::decode(&decoded_qr).unwrap_or_else(|e| {
        eprintln!("error: QR decode failed: {}", e);
        std::process::exit(1);
    });

    // Print message bytes as UTF-8 (lossy) followed by newline
    println!("{}", String::from_utf8_lossy(&message));
}

// ─── codecs subcommand ────────────────────────────────────────────────────────

fn cmd_list_codecs() {
    println!("Available codecs:");
    for name in &["xor", "accumulator", "biased", "windowed", "multilayer", "audio"] {
        println!("  {}", name);
    }
}

// ─── usage ────────────────────────────────────────────────────────────────────

fn print_usage() {
    println!("Usage: qrstatic <command> [options]");
    println!();
    println!("Commands:");
    println!("  encode   --codec <name> --frames <n> --key <key> <message>");
    println!("  decode   --codec <name> --key <key> < frames.json");
    println!("  codecs   List available codecs");
    println!();
    println!("Options:");
    println!("  --codec   Codec to use (default: xor)");
    println!("  --frames  Number of frames to generate (default: 10)");
    println!("  --key     Secret key string (default: default)");
}

// ─── helpers ─────────────────────────────────────────────────────────────────

/// Extract the value following `flag` in `args`.
fn parse_flag<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1).map(|s| s.as_str()))
}

/// Return the first argument that is not a flag name or flag value.
///
/// Walk through args: skip any element that starts with "--" (flag name) and
/// skip the element immediately following a flag name (flag value). The first
/// remaining element is the positional argument.
fn positional_arg(args: &[String]) -> Option<String> {
    let mut skip_next = false;
    for arg in args {
        if skip_next {
            skip_next = false;
            continue;
        }
        if arg.starts_with("--") {
            skip_next = true;
            continue;
        }
        return Some(arg.clone());
    }
    None
}

/// Minimal JSON parser for `[[[i32, ...], ...], ...]` (3-level nested arrays).
///
/// This is hand-rolled to avoid any external dependencies.
fn parse_frames_json(input: &str) -> Result<Vec<qrstatic::Frame>, String> {
    let s = input.trim();
    // Strip outer array brackets
    let s = strip_brackets(s, '[', ']')?;
    if s.trim().is_empty() {
        return Ok(vec![]);
    }

    let mut frames = Vec::new();
    for frame_str in split_top_level(s, '[', ']') {
        let frame_str = frame_str.trim();
        let inner = strip_brackets(frame_str, '[', ']')?;
        let mut rows = Vec::new();
        for row_str in split_top_level(inner, '[', ']') {
            let row_str = row_str.trim();
            let inner_row = strip_brackets(row_str, '[', ']')?;
            let mut row = Vec::new();
            for token in inner_row.split(',') {
                let token = token.trim();
                if token.is_empty() {
                    continue;
                }
                let val: i32 = token.parse().map_err(|_| format!("invalid number: '{}'", token))?;
                row.push(val);
            }
            rows.push(row);
        }
        frames.push(qrstatic::Frame::from_data(rows));
    }
    Ok(frames)
}

/// Strip leading/trailing bracket characters, returning the content between them.
fn strip_brackets(s: &str, open: char, close: char) -> Result<&str, String> {
    let s = s.trim();
    if !s.starts_with(open) || !s.ends_with(close) {
        return Err(format!(
            "expected '{}...{}', got: {}",
            open,
            close,
            if s.len() > 40 { &s[..40] } else { s }
        ));
    }
    Ok(&s[open.len_utf8()..s.len() - close.len_utf8()])
}

/// Split a string into top-level `[...]` tokens, ignoring nested brackets.
fn split_top_level(s: &str, open: char, close: char) -> Vec<&str> {
    let mut result = Vec::new();
    let mut depth = 0i32;
    let mut start = None;
    for (i, ch) in s.char_indices() {
        if ch == open {
            if depth == 0 {
                start = Some(i);
            }
            depth += 1;
        } else if ch == close {
            depth -= 1;
            if depth == 0 {
                if let Some(s_pos) = start {
                    result.push(&s[s_pos..=i]);
                    start = None;
                }
            }
        }
    }
    result
}
