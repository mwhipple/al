# al

> [!NOTE]
> I'll be jamming a bunch of mess through this repo in December 2026
> while getting dogfooding going (and then using this tool itself
> to help clean things up), including some temporary kludges and
> things like sprawling commits. This should all be cleaned up
> by the end of the year (at which point this meesage will be removed).

> [!NOTE]
> In the interest of dogfooding, Al is now being used to write itself.
> That work is coordinated on the
> [project board](https://github.com/users/mwhipple/projects/1).

Most information should be in the source itself and able to read
on the [generated documentation site](https://mwhipple.github.io/al).

Assorted information will be tracked in the
[repository discussions](github.com/mwhipple/al/discussions).

Upcoming work is tracked in the
[repository issues](https://github.com/mwhipple/al/issues).

## Specifications

Behaviour is specified in Gherkin feature files under `tests/features`. Those
feature files are executable, and running them is:

```console
make spec
```

`make check` runs the same specifications, because it runs `cargo test` and the
feature files are a test target of the crate.

`scripts/spec_can_fail` demonstrates that the specifications can fail: it
applies a known violation to the code under specification, asserts that the
suite reports failure, and restores the working tree.
