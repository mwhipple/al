//! Steps specifying the behaviour of the published documentation site.
//!
//! The site is specified as an artifact rather than as a workflow: what matters
//! is what would be published, so these steps build the site using the same
//! script the Pages workflow runs and then assert properties of the result.

use std::path::{Path, PathBuf};
use std::process::Command;

use cucumber::{given, then};

use crate::World;

/// The directory the site is published from.
fn site_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("target/doc")
}

/// Every value of an attribute in an HTML document, in the order they appear.
fn attr_values(document: &Path, attribute: &str) -> Vec<String> {
    let text = std::fs::read_to_string(document)
        .unwrap_or_else(|e| panic!("{} should be readable: {e}", document.display()));

    let needle = format!("{attribute}=\"");
    let mut found = Vec::new();
    let mut rest = text.as_str();

    while let Some(start) = rest.find(&needle) {
        rest = &rest[start + needle.len()..];

        match rest.find('"') {
            Some(end) => {
                found.push(rest[..end].to_string());
                rest = &rest[end..];
            }
            None => break,
        }
    }

    found
}

/// Resolve a relative href against the directory holding the document it came from.
fn resolve(from: &Path, href: &str) -> PathBuf {
    from.parent()
        .unwrap_or_else(|| panic!("{} should have a directory", from.display()))
        .join(href)
}

#[given("the documentation site has been built")]
async fn the_documentation_site_is_built(w: &mut World) {
    let status = Command::new("scripts/docs_site")
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")))
        .status()
        .expect("the site build script should be runnable");

    assert!(
        status.success(),
        "the documentation site should build; the mdbook toolchain must be installed"
    );

    w.site = Some(site_dir());
}

#[then("the site holds the book")]
async fn the_site_holds_the_book(w: &mut World) {
    let book = w
        .site
        .as_ref()
        .expect("the site should have been built")
        .join("book/index.html");

    assert!(
        book.exists(),
        "the published site should hold the book at {}",
        book.display()
    );
}

#[then("the site holds the rustdoc reference")]
async fn the_site_holds_the_rustdoc_reference(w: &mut World) {
    let reference = w
        .site
        .as_ref()
        .expect("the site should have been built")
        .join("al/index.html");

    assert!(
        reference.exists(),
        "the published site should hold the rustdoc reference at {}",
        reference.display()
    );
}

#[then("the book links to the rustdoc reference")]
async fn the_book_links_to_the_rustdoc_reference(w: &mut World) {
    let site = w.site.as_ref().expect("the site should have been built");
    let page = site.join("book/index.html");

    let link = attr_values(&page, "href")
        .into_iter()
        .find(|href| href.contains("al/index.html"))
        .unwrap_or_else(|| panic!("the book should link to the rustdoc reference"));

    w.site_link = Some((page, link));
}

#[then("the rustdoc reference links to the book")]
async fn the_rustdoc_reference_links_to_the_book(w: &mut World) {
    let site = w.site.as_ref().expect("the site should have been built");
    let page = site.join("al/index.html");

    let link = attr_values(&page, "href")
        .into_iter()
        .find(|href| href.contains("book/index.html"))
        .unwrap_or_else(|| panic!("the rustdoc reference should link to the book"));

    w.site_link = Some((page, link));
}

#[then("that link resolves to a page in the site")]
async fn that_link_resolves_to_a_page(w: &mut World) {
    let (page, link) = w
        .site_link
        .take()
        .expect("a link should have been found first");

    let target = resolve(&page, &link);

    assert!(
        target.exists(),
        "the link {} should resolve to an existing page at {}",
        link,
        target.display()
    );
}

#[then("the built book holds a mermaid diagram")]
async fn the_built_book_holds_a_mermaid_diagram(w: &mut World) {
    let site = w.site.as_ref().expect("the site should have been built");
    let page = site.join("book/architecture.html");

    let text = std::fs::read_to_string(&page)
        .unwrap_or_else(|e| panic!("{} should be readable: {e}", page.display()));

    assert!(
        text.contains("class=\"mermaid\""),
        "the built book should hold a mermaid diagram"
    );
    assert!(
        !text.contains("```"),
        "the mermaid diagram should be processed rather than left as a source fence"
    );
}

#[then("the built book loads a mermaid renderer")]
async fn the_built_book_loads_a_mermaid_renderer(w: &mut World) {
    let site = w.site.as_ref().expect("the site should have been built");
    let book = site.join("book");
    let page = book.join("architecture.html");

    let loaded = attr_values(&page, "src")
        .iter()
        .any(|src| src.contains("mermaid"));

    assert!(
        loaded,
        "the built book should load a mermaid renderer, without which the diagram would not render"
    );

    let asset = std::fs::read_dir(&book)
        .expect("the built book should be a directory")
        .filter_map(|entry| entry.ok())
        .any(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("mermaid")
        });

    assert!(
        asset,
        "the built book should hold the mermaid renderer asset"
    );
}
