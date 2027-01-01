//! Steps specifying the structure tr7 composes and the Rust side reads back.

use cucumber::{then, when};

use crate::World;

#[when("Scheme composes an association list of a host and a port")]
async fn scheme_composes_an_association_list(w: &mut World) {
    let mut engine = al::tr7::Engine::new().expect("the interpreter should start");

    let composed = engine
        .run(r#"(list (cons "host" "localhost") (cons "port" 8080))"#)
        .expect("the composed structure should evaluate");

    // The values belong to the interpreter that composed them, so they are
    // copied out into owned strings before it goes out of scope.
    w.tr7_entries = Some(read_association_list(composed));
}

/// Read a composed association list back as data.
///
/// The walk is bounded by the list's length rather than by a test for the empty
/// list, because tr7 exposes no predicate for the value that terminates one.
fn read_association_list(composed: al::tr7::Value) -> Vec<(String, String)> {
    let count = al::tr7::list_length(composed);
    assert!(count >= 0, "Scheme should compose a proper list, got {count}");

    let mut entries = Vec::new();
    let mut cursor = composed;
    for _ in 0..count {
        let pair = al::tr7::car(cursor);
        let key = al::tr7::string_to_owned(al::tr7::car(pair)).expect("the key should be a string");

        let value = al::tr7::cdr(pair);
        let value = match al::tr7::string_to_owned(value) {
            Some(text) => text,
            None => format!("{}", al::tr7::to_int(value)),
        };

        entries.push((key, value));
        cursor = al::tr7::cdr(cursor);
    }

    entries
}

#[then("Rust observes two entries")]
async fn rust_observes_two_entries(w: &mut World) {
    let entries = w.tr7_entries.as_ref().expect("a structure should have been composed");

    assert_eq!(
        entries.len(),
        2,
        "Rust should observe every entry Scheme composed"
    );
}

#[then(expr = "Rust observes the entry {string} with the value {string}")]
async fn rust_observes_the_entry(w: &mut World, key: String, value: String) {
    let entries = w.tr7_entries.as_ref().expect("a structure should have been composed");

    let observed = entries
        .iter()
        .find(|(observed_key, _)| observed_key == &key)
        .unwrap_or_else(|| panic!("Rust should observe the entry {key:?}"));

    assert_eq!(
        &observed.1, &value,
        "the entry {key:?} should carry the value Scheme composed"
    );
}
