//! Example: tr7 composes a data structure that Rust reads back.
//!
//! Scheme builds an association list; the Rust side walks it and reports what
//! it found. This is the embedding pattern tr7's own `examples/demo-c.c`
//! demonstrates, narrowed to what the first acceptance criterion requires.

use al::tr7::{self, Value};
use anyhow::bail;

fn main() -> anyhow::Result<()> {
    let mut engine = tr7::Engine::new()?;

    // tr7 composes the structure.
    let composed = engine.run(r#"(list (cons "host" "localhost") (cons "port" 8080))"#)?;

    // Rust reads it back. tr7 bounds the walk by the list's length rather than
    // by testing for the empty list, because tr7 exposes no predicate for it.
    let count = tr7::list_length(composed);
    if count < 0 {
        bail!("tr7 did not compose a proper list");
    }

    let mut entries: Vec<(String, String)> = Vec::new();
    let mut cursor = composed;
    for _ in 0..count {
        let pair = tr7::car(cursor);
        let key = tr7::string_to_owned(tr7::car(pair)).expect("association key is a string");
        entries.push((key, render(tr7::cdr(pair))));
        cursor = tr7::cdr(cursor);
    }

    for (key, value) in &entries {
        println!("{key} = {value}");
    }

    Ok(())
}

/// Render one composed value as text.
fn render(value: Value) -> String {
    if tr7::is_string(value) {
        tr7::string_to_owned(value).expect("string value")
    } else {
        format!("{}", tr7::to_int(value))
    }
}
