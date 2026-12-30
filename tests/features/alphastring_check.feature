Feature: alphastring functional check

  The check verifies a C program produced by the `alphastring` case. The program
  takes a string from its command line and prints its characters in alphabetical
  order, so `tree` yields `eert`.

  What a caller relies on is the contract rather than the method. The check is
  given the name of the produced file, compiles it, exercises it, and reports the
  outcome as a single number on stdout: `0` when every input is sorted correctly,
  and otherwise `15000000` multiplied by the number of inputs that were not.

  The number of inputs the check exercises is not fixed by the ticket, so these
  scenarios assert the multiple property rather than a particular count. Asserting
  a count would specify the check's input set, which is the check's own concern.

  Scenario: A program that sorts every input is reported as passing
    Given a C program that prints its argument in alphabetical order
    When the check is run against it
    Then the check reports 0

  Scenario: A program that does not sort is reported as a multiple of 15000000
    Given a C program that prints its argument unchanged
    When the check is run against it
    Then the check reports a positive multiple of 15000000
