Feature: session_trace

  A session log records tool invocations in a nested format that is expensive to
  rediscover on every analysis. The trace is obtained in a single invocation, so
  a caller does not need to know the record schema to extract from a log.

  Scenario: The task that initiated a session is recovered
    Given the session log fixture directory
    When the trace is requested for that directory
    Then the first session's task is "Inspect the failing build and report the exit status"

  Scenario: Tool invocations are listed in the order they were made
    Given the session log fixture directory
    When the trace is requested for that directory
    Then the first session made 4 tool invocations
    And the first session's first invocation ran "cargo test --test specs"
    And the first session's second invocation ran "make spec"

  Scenario: A non-zero exit is reported with its captured output
    Given the session log fixture directory
    When the trace is requested for that directory
    Then the first session's second invocation exited 2
    And the first session's second invocation reported stderr "error: test failed"

  Scenario: A tool-level failure is reported distinctly from a non-zero exit
    Given the session log fixture directory
    When the trace is requested for that directory
    Then the first session's third invocation failed at the tool level
    And the first session's third invocation reported "tool execution timed out after 120s"

  Scenario: A session-level error is reported distinctly from a command's exit status
    Given the session log fixture directory
    When the trace is requested for that directory
    Then the first session reported 1 session-level error of kind "contextLengthExceeded"

  Scenario: A request that was never answered is reported as such
    Given the session log fixture directory
    When the trace is requested for that directory
    Then the first session's fourth invocation was never answered

  Scenario: A log still being appended to does not prevent a trace
    Given the session log fixture directory
    When the trace is requested for that directory
    Then the command succeeds
    And the first session made 4 tool invocations

  Scenario: A sample of sessions can be selected by count
    Given the session log fixture directory
    When a sample of 1 sessions is requested
    Then 1 session is traced
    And the traced session is "alpha"

  Scenario: Named sessions can be selected
    Given the session log fixture directory
    When the session "beta" is requested
    Then 1 session is traced
    And the traced session is "beta"
