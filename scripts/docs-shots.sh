#!/usr/bin/env bash
#
# Regenerates the screenshots in docs/src/images and the landing page's
# docs/landing/screenshot.png: runs the acceptance suite (scripts/acceptance.sh, on a virtual X
# display; see .claude/skills/gui/SKILL.md for the packages) and crops each shot the docs use to
# the app's window. Nothing reaches GitHub.
#
# Usage: scripts/docs-shots.sh
#
set -euo pipefail

root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$root"

bash scripts/acceptance.sh open diff pull tour patch tests settings session docs

shots="local/acceptance"
dest="docs/src/images"
mkdir -p "$dest"

# The window is 1400x860 at (102, 70) on the suite's 1600x1000 display.
crop() { # crop SHOT NAME [DIR]
  local to="${3:-$dest}/$2.png"
  convert "$shots/$1.png" -crop 1400x860+102+70 +repage -strip "$to"
  echo "$to"
}

crop open-annotate code
crop diff-lib diff
crop pull-docs pull
crop docs-question question
crop tour-step1 tour
crop docs-findings findings
crop patch-proposed patch
crop tests-all tests
crop session-message message
crop docs-vim vim
crop docs-conflicts conflicts
crop docs-wand conflicts-wand
crop settings-dark dark
crop settings-settings-tab settings
crop pull-docs screenshot docs/landing
