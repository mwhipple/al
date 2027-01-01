Feature: documentation site

  The documentation is published as a single site holding both the book and the
  rustdoc reference. What is specified here is a property of the published
  artifact rather than of the workflow that produces it: both halves are
  present, they link to one another, and diagrams are rendered rather than left
  as source.

  Scenario: The published site holds both the book and the rustdoc reference
    Given the documentation site has been built
    Then the site holds the book
    And the site holds the rustdoc reference

  Scenario: The book links to the rustdoc reference
    Given the documentation site has been built
    Then the book links to the rustdoc reference
    And that link resolves to a page in the site

  Scenario: The rustdoc reference links to the book
    Given the documentation site has been built
    Then the rustdoc reference links to the book
    And that link resolves to a page in the site

  Scenario: A mermaid diagram is rendered in the built book
    Given the documentation site has been built
    Then the built book holds a mermaid diagram
    And the built book loads a mermaid renderer
