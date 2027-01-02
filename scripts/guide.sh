#!/usr/bin/env bash
#
# guide.sh - record what a script reads from its environment, and expand that
# record into the script's help.
#
# This file is sourced, not run. A script sources it, documents each variable
# at the point the variable is declared, and expands the record where its
# usage text is written:
#
#   source "$HERE/guide.sh"
#
#   guide::variable PROJECT "project to dispatch from (required)"
#   declare PROJECT="${PROJECT:-}"
#
#   guide::environment
#
# The documentation is written once, beside the declaration it describes, so
# the help cannot drift away from the code that reads the variable.
#
# Expansion only. Nothing here branches on what was recorded, so the record
# stays a list of names and their documentation, and the help stays a list of
# lines aligned to the widest name.

# Hold the names of the variables this script reads, in the order they were
# documented. GUIDE_VARIABLES and GUIDE_DOCUMENTATION are indexed together.
declare -a GUIDE_VARIABLES=()
declare -a GUIDE_DOCUMENTATION=()

# Record the documentation for one environment variable.
#
#   guide::variable NAME "what it is for (required)"
#
# The documentation is expanded verbatim into the help, so a variable with no
# default says so there and a variable with one states it.
guide::variable() {
  GUIDE_VARIABLES+=("$1")
  GUIDE_DOCUMENTATION+=("$2")
}

# Write the Environment section of the help, one line per documented variable.
#
# The names are aligned to the widest name recorded, so a long name does not
# push the rest of the section out of column.
guide::environment() {
  local i width=0

  for i in "${!GUIDE_VARIABLES[@]}"; do
    width=$(( width > ${#GUIDE_VARIABLES[i]} ? width : ${#GUIDE_VARIABLES[i]} ))
  done

  printf 'Environment:\n'
  for i in "${!GUIDE_VARIABLES[@]}"; do
    printf '  %-*s  %s\n' "$width" "${GUIDE_VARIABLES[i]}" "${GUIDE_DOCUMENTATION[i]}"
  done
}
