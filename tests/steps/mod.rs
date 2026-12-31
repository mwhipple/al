//! Step definitions, grouped by the kind of thing they specify.

mod bash;
mod bindings;
mod gh_dispatch;
mod rust;

use crate::World;

/// Render a step's text against the metaconstants the scenario has bound.
///
/// A step's parameter may name a metaconstant rather than state a value, so
/// that the spec says what a value is for instead of what it happens to be.
/// Rendering happens here rather than in each step, so that no step has to know
/// which of its parameters may name one.
pub fn interpolate(w: &World, text: &str) -> String {
    let template = mustache::compile_str(text)
        .unwrap_or_else(|e| panic!("{text:?} should be a usable template: {e}"));

    template
        .render_to_string(&w.bindings)
        .unwrap_or_else(|e| panic!("{text:?} should render against the bindings: {e}"))
}

/// Render a step's parameter and read it as a number.
///
/// The parameter may be a number or a metaconstant naming one; either way what
/// the step goes on to use is the number.
pub fn interpolate_number(w: &World, text: &str) -> u32 {
    let rendered = interpolate(w, text);

    rendered.parse().unwrap_or_else(|e| {
        panic!(
            "{text:?} should name a metaconstant holding a number; \
             {rendered:?} is not one: {e}"
        )
    })
}
