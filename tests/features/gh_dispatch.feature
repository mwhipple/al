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

  Scenario: A change requested is dispatched to the fixer
    Given a project numbered 1
    And an issue numbered 108 in status "Changes requested" with urgency "Today"
    When the dispatcher runs
    Then the dispatcher exits with status 20
    And the dispatch names issue 108 and the role "fixer"

  Scenario: A backlog issue is dispatched to the groomer
    Given a project numbered 1
    And an issue numbered 108 in status "Backlog" with urgency "Today"
    When the dispatcher runs
    Then the dispatcher exits with status 20
    And the dispatch names issue 108 and the role "groomer"

  Scenario: An issue in a status that names no role is not dispatched
    Given a project numbered 1
    And an issue numbered 108 in status "Waiting" with urgency "Today"
    When the dispatcher runs
    Then the dispatcher exits with status 0
    And nothing is dispatched
    And the board is unchanged

  Scenario: Yesterday outranks today
    Given a project numbered 1
    And an issue numbered 100 in status "Ready" with urgency "Today"
    And an issue numbered 108 in status "In progress" with urgency "Yesterday"
    When the dispatcher runs
    Then the dispatcher exits with status 20
    And the dispatch names issue 108 and the role "implementor"

  Scenario: A project owned by an organization is found
    Given a project numbered 1
    And the project is owned by an "organization"
    And an issue numbered 108 in status "In progress" with urgency "Today"
    When the dispatcher runs
    Then the dispatcher exits with status 20
    And the dispatch names issue 108 and the role "implementor"

  Scenario: A project that does not exist is reported
    Given a project numbered 7
    And no such project exists
    When the dispatcher runs
    Then the dispatcher exits with status 1
    And the dispatcher reports "no project numbered 7 owned by mwhipple"

  Scenario: A project reference that is not a number is reported
    Given the project is "not-a-number"
    When the dispatcher runs
    Then the dispatcher exits with status 1
    And the dispatcher reports "PROJECT number must be an integer"

  Scenario: A repository that is not OWNER/REPO is reported
    Given the repository is "just-a-repo"
    When the dispatcher runs
    Then the dispatcher exits with status 1
    And the dispatcher reports "REPO must be OWNER/REPO"

  Scenario: A board served in small pages is read to the end
    Given a project numbered 1
    And the board is served in pages of 1
    And an issue numbered 100 in status "Ready" with urgency "Soon"
    And an issue numbered 108 in status "In progress" with urgency "Today"
    When the dispatcher runs
    Then the dispatcher exits with status 20
    And the dispatch names issue 108 and the role "implementor"

  # The exit status is deliberately not asserted in either scenario below. A
  # failed read of the board is reported, but the run goes on to finish as
  # though there was nothing to do, and the diagnostic is emitted once per read
  # of the board. That is recorded here as observed behaviour rather than
  # specified as intended: whether a failed read should fail the run is a
  # question raised on the ticket, and asserting the status would settle it
  # without an answer.

  Scenario: A call that fails is reported
    Given a project numbered 1
    And an issue numbered 108 in status "In progress" with urgency "Today"
    And a call to the API fails
    When the dispatcher runs
    Then the dispatcher reports "gh api graphql failed"

  Scenario: An error reported by the API is passed on
    Given a project numbered 1
    And an issue numbered 108 in status "In progress" with urgency "Today"
    And a call to the API reports an error "something went wrong"
    When the dispatcher runs
    Then the dispatcher reports "something went wrong"

  Scenario: The dispatcher explains itself when asked
    Given the dispatcher is invoked with "--help"
    When the dispatcher runs
    Then the dispatcher exits with status 0
    And the dispatcher reports "GH_DISPATCH_GRAPH"

  Scenario: An unexpected argument is reported
    Given the dispatcher is invoked with "nonsense"
    When the dispatcher runs
    Then the dispatcher exits with status 1
    And the dispatcher reports "unexpected argument"
