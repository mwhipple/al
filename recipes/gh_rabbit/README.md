# gh_rabbit

Implement a workflow that is driven off of a GitHub project.

These should be provided a link to the project.

These document could benefit from some mermaid visualizations.

## Statuses and Stakeholders

This expects the following statuses:
- Backlog
- Blocked
- Ready
- In progress
- In review
- Changes requested
- Done

On a high level those help define who whould be looking at tickets.

The agent will work on issues that are in any of:
- Backlog
- Ready
- In progress
- Changes requested

Human input is expected for tickets in
- Blocked (without a blocking ticket)
- In review

## Transitions

Here's a finer grained definition of how tickets move through the board.

### Backlog->Ready (Agent)

The ticket has been groomed and seems to have enough information
to inform implementation and validation.

#### Output

Grooming notes will be added to the ticket.

### Backlog->Blocked (Agent)

The ticket lacks sufficient information to implement.

> ![NOTE]
> Tickets can also be manuall moved to Blocked if they are
> dependent upon other tickets. These will automatically be
> moved back to the backlog once those tickets are completed.

#### Output

The ticket will include such open questions and concerns.

### Blocked->Backlog

#### (Human)

Questions raised during grooming have been addressed.

#### (Script or Human)

Other dependent work has been resolved.

### Ready->In progress (Agent)

Implementation discovery/design has been done.

#### Output

The ticket will include an Implementation Plan section with
proposed steps.

### In progress->In review (Agent)

The planned implementation (prospectively revised) has been completed

#### Output

A Pull Request has been opened with the implementation.

### In review->Changes requested (Human)

The Pull Request has been reviewed with requested changes or feedback.

#### Output

The PR will be commented with comments and questions.

### Changes requested->In review (Agent)

PR feedback has been addressed

#### Output

Each thread in the PR has been given a response,
and the PR content has been udpated as appropriate.

### In review->Done (Human)

The PR has been accepted and merged.
