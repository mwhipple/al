Feature: Token estimation

  The estimate is deliberately coarse. It is intended to be compared against a
  threshold rather than treated as an exact figure, so what matters is that it
  is never empty when there is something to count, and that it covers the whole
  request rather than only part of it.

  Scenario: Empty text is estimated as empty
    Given an empty text
    When the text is estimated
    Then the estimate is 0 tokens

  Scenario: Any non-empty text is estimated as at least one token
    Given the text "a"
    When the text is estimated
    Then the estimate is at least 1 token

  Scenario: The system prompt is part of the request being estimated
    Given a conversation containing "first" and "second"
    When it is estimated without a system prompt
    And it is estimated with the system prompt "system"
    Then the estimate including the system prompt is larger
