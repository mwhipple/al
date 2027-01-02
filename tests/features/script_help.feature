Feature: script help

  Every script documents the environment variables it reads in its own help
  output. That documentation is written once, at the point the variable is
  declared, and expanded into the usage text.

  What a caller relies on is the help output itself: that every variable the
  script reads is named there, that its default is stated when it has one, and
  that it is stated as required when there is no default to fall back on. The
  specification asserts on that output and never on the function that produced
  it, so the documentation can be consolidated without restating how.

  Scenario Outline: A script names every environment variable it reads
    Given the script "<script>"
    When it is asked for its help
    Then the command succeeds
    And the help names the variable "<variable>"

    Examples:
      | script           | variable          |
      | gh_dispatch      | PROJECT           |
      | gh_dispatch      | REPO              |
      | gh_dispatch      | PAGE_SIZE         |
      | gh_dispatch      | GH_DISPATCH_GRAPH |
      | gh_project_field | PROJECT           |
      | gh_project_field | REPO              |
      | gh_project_field | FIELD             |
      | gh_project_field | OPTION            |
      | gh_project_field | PAGE_SIZE         |
      | gh_issue_graph   | REPO              |
      | gh_issue_graph   | STATES            |
      | gh_issue_graph   | PAGE_SIZE         |
      | gh_issue_sweep   | REPO              |
      | gh_issue_sweep   | STATES            |
      | gh_issue_sweep   | PAGE_SIZE         |

  Scenario: A variable that has a default states it
    Given the script "gh_dispatch"
    When it is asked for its help
    Then the help gives the default "100" for the variable "PAGE_SIZE"

  Scenario: A variable required by only one command says which
    Given the script "gh_project_field"
    When it is asked for its help
    Then the help says the variable "FIELD" is required

  Scenario: A variable is documented once, not twice
    Given the script "gh_dispatch"
    When it is asked for its help
    Then the help names the variable "PROJECT" exactly once
    And the help names the variable "REPO" exactly once
    And the help names the variable "PAGE_SIZE" exactly once
    And the help names the variable "GH_DISPATCH_GRAPH" exactly once

  Scenario: A variable that has no default is stated as required
    Given the script "gh_dispatch"
    When it is asked for its help
    Then the help says the variable "PROJECT" is required
