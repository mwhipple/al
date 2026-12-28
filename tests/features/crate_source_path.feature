Feature: crate_source_path

  The script resolves a dependency crate's source directory so that the caller
  does not have to probe the filesystem for it. What a caller relies on is the
  contract: the path arrives on stdout and can be captured directly, the two
  spellings cargo uses for a crate name are interchangeable, and a name that is
  not present is reported as such rather than silently resolving to nothing.

  Scenario: A resolved crate is reported as an absolute path
    Given a registry containing "oi-kit-agent" at version "0.1.0-alpha.15"
    When the crate "oi-kit-agent" is resolved
    Then the command succeeds
    And the path on stdout is an absolute path

  Scenario: Hyphens and underscores name the same crate
    Given a registry containing "oi-kit-agent" at version "0.1.0-alpha.15"
    When the crate "oi_kit_agent" is resolved
    And the crate "oi-kit-agent" is resolved
    Then both resolutions name the same absolute path

  Scenario: A crate that is not present is reported as such
    Given a registry containing "oi-kit-agent" at version "0.1.0-alpha.15"
    When the crate "no_such_crate" is resolved
    Then the command fails
    And the diagnostics name "no_such_crate"
