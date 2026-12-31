Feature: tr7 composes a structure that Rust reads

  The interpreter is embedded so that Scheme code can compose a data structure
  and the Rust side can read it back. What matters is that the structure Rust
  observes is the one Scheme composed, and that it is read as data rather than
  recovered from rendered text.

  Scenario: A structure composed in Scheme is read back by Rust
    When Scheme composes an association list of a host and a port
    Then Rust observes two entries
    And Rust observes the entry "host" with the value "localhost"
    And Rust observes the entry "port" with the value "8080"
