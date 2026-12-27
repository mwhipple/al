Feature: gh_dispatch

  The dispatcher decides which issue on a board should be worked on next, and
  moves issues whose block has been lifted back into the queue for grooming.

  Background:
    Given the GitHub API is stubbed

  Scenario: An issue in progress is dispatched to the implementor
    Given a project numbered 1
    And an issue numbered 108 in status "In progress" with urgency "Today"
    When the dispatcher runs
    Then the dispatcher exits with status 20
    And the dispatch names issue 108 and the role "implementor"
    And the board is unchanged

  Scenario: The most urgent issue is dispatched ahead of a less urgent one
    Given a project numbered 1
    And an issue numbered 100 in status "Ready" with urgency "Soon"
    And an issue numbered 108 in status "In progress" with urgency "Today"
    When the dispatcher runs
    Then the dispatcher exits with status 20
    And the dispatch names issue 108 and the role "implementor"

  Scenario: A tie in urgency is broken by issue number
    Given a project numbered 1
    And an issue numbered 108 in status "Ready" with urgency "Today"
    And an issue numbered 90 in status "Ready" with urgency "Today"
    When the dispatcher runs
    Then the dispatcher exits with status 20
    And the dispatch names issue 90 and the role "planner"

  Scenario: An issue with no urgency is dispatched only when nothing else is
    Given a project numbered 1
    And an issue numbered 108 in status "Ready" with no urgency
    When the dispatcher runs
    Then the dispatcher exits with status 20
    And the dispatch names issue 108 and the role "planner"

  Scenario: A blocked issue whose blocker is closed is moved back to the backlog
    Given a project numbered 1
    And an issue numbered 108 in status "Blocked" with urgency "Today"
    And issue 108 is blocked by issue 90 whose state is "CLOSED"
    When the dispatcher runs
    Then the dispatcher exits with status 10
    And the board records a move of the item for issue 108 to the option "Backlog"

  Scenario: A blocked issue whose blocker is still open stays blocked
    Given a project numbered 1
    And an issue numbered 108 in status "Blocked" with urgency "Today"
    And issue 108 is blocked by issue 90 whose state is "OPEN"
    When the dispatcher runs
    Then the dispatcher exits with status 0
    And nothing is dispatched
    And the board is unchanged

  Scenario: A board with nothing to work on dispatches nothing
    Given a project numbered 1
    And an issue numbered 108 in status "Done" with urgency "Today"
    When the dispatcher runs
    Then the dispatcher exits with status 0
    And nothing is dispatched
    And the board is unchanged
