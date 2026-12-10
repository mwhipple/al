# Recipes

Capture prompts for common tasks.

These will start off in a fairly rough state to meet Al where it is,
but will evolve alongside the functionality that is provided and
wider prompt and context management strategies.

## Prompt Composition

For now this expects everything to be passed through stdin, which will evolve
(basically into a more polished version of what is there now) and be
documented (including more support for system prompts).

`cat` will be used for this: where the combination of multiple files
and shell functionaliy like process substitution support flexible composition.

### Comments

Basic support for comments will involve simplified use of HTML style comments,
where any line starting with `<!--` will be removed using a basic grep filter.
