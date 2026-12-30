Feature: evaluation harness run

  The harness runs `al` against one config and one case, and appends the result
  to the log for the tuple of config and case. What a caller relies on is the
  logged line: a timestamp followed by a series of numbers, the goal being the
  lowest sum possible.

  A stand-in stands in for `al` and for the checks, so that the harness's
  contract is specified without a model. The stand-in is selected through the
  harness's own override, which exists so that a specification can substitute
  one.

  Scenario: A run appends a line of a timestamp followed by numbers
    Given a harness root with a config named "config1" and a case named "alphastring"
    And a stand-in for al
    And a check reporting 0
    When the harness is run for config "config1" and case "alphastring"
    Then the log "config1_alphastring.log" holds one line
    And the line begins with a timestamp of the form YYYY-MM-DDTHH:MM
    And the rest of the line is a series of numbers

  Scenario: The result of each check is carried in the line
    Given a harness root with a config named "config1" and a case named "alphastring"
    And a stand-in for al
    And a check reporting 0
    And a check reporting 15000000
    When the harness is run for config "config1" and case "alphastring"
    Then the line carries the results 0 and 15000000

  Scenario: A second run appends another line to the log
    Given a harness root with a config named "config1" and a case named "alphastring"
    And a stand-in for al
    And a check reporting 0
    When the harness is run for config "config1" and case "alphastring"
    And the harness is run for config "config1" and case "alphastring"
    Then the log "config1_alphastring.log" holds two lines

  Scenario: al is run with the indicated config and the case's prompt
    Given a harness root with a config named "config1" and a case named "alphastring"
    And a stand-in for al
    When the harness is run for config "config1" and case "alphastring"
    Then al was given the config "config1"
    And al was given the prompt of the case
