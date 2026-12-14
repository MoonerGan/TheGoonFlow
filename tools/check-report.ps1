# The three-state check vocabulary (#80 step 4), dot-sourced by verify-artifact.ps1.
#
# It lives here for one reason: the mapping from a child script's exit code to a state
# is the thing that decides whether a skipped check becomes a pass. If it were inline in
# verify-artifact.ps1, testing it would mean running verify-artifact, which launches the
# artifact - so it would never be tested, and an untested mapping is exactly the defect
# this file exists to stop.
#
# Convention, shared by every child script (smoke-release.ps1, close-exit-test.ps1,
# panic-tap-test.ps1, webview-embedded-test.ps1):
#
#   0  the check ran and its condition held      -> PASS
#   4  the check could not run / does not apply  -> NOT MEASURED (never a soft pass)
#   any other non-zero, including a crash        -> FAIL
#
# "Anything unknown is a failure" is deliberate: a script that died halfway has earned
# nothing, and treating an unknown status as success is how an artifact got signed off
# while half its checks never ran.
$script:pass = 0
$script:fail = 0
$script:unmeasured = 0

function StateOfChild([int]$code) {
  if ($code -eq 0) { return 'pass' }
  if ($code -eq 4) { return 'not-measured' }
  return 'fail'
}

function Report([string]$name, [string]$state, [string]$detail) {
  switch ($state) {
    'pass' { $script:pass += 1 }
    'fail' { $script:fail += 1 }
    'not-measured' { $script:unmeasured += 1 }
    default {
      # a state outside the vocabulary is a bug in the caller, and defaulting it to
      # "pass" is the sin this whole file is about. The name is captured first: an
      # earlier version reported "unknown state 'fail'", because $state had already
      # been overwritten by the time the line was printed.
      $given = $state
      $script:fail += 1
      $state = 'fail'
      $detail = "unknown state '$given' from the caller: $detail"
    }
  }
  "{0,-13} {1}{2}" -f $state.ToUpper(), $name, $(if ($detail) { " - $detail" } else { '' })
}

function ChecksLine {
  "checks: $script:pass passed, $script:fail failed, $script:unmeasured not measured"
}

# The run's exit code: a failure outranks everything, and a run that measured less than
# it claims exits 4 so a caller can tell "not measured" apart from "clean".
function ChecksExit {
  if ($script:fail) { return 1 }
  if ($script:unmeasured) { return 4 }
  return 0
}
