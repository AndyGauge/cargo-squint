#!/bin/sh
# Symposium PostToolUse hook: hand the event (stdin) to `cargo squint hook`, which prints
# the edited file's findings for the agent. Without cargo-squint on PATH, say nothing:
# building it here would run past the hook's time budget.
if command -v cargo-squint >/dev/null 2>&1; then
  exec cargo-squint squint hook
fi
exit 0
