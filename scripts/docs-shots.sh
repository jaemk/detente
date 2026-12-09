#!/usr/bin/env bash
#
# Regenerates the screenshots in docs/src/images: runs the acceptance suite (scripts/acceptance.sh,
# on a virtual X display; see .claude/skills/gui/SKILL.md for the packages) and crops each shot
# the docs use to the app's window. Nothing reaches GitHub.
#
# Usage: scripts/docs-shots.sh
#
set -euo pipefail

root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$root"

bash scripts/acceptance.sh open diff pull tour patch settings session docs

shots="local/acceptance"
dest="docs/src/images"
mkdir -p "$dest"

# The window is 1400x860 at (102, 70) on the suite's 1600x1000 display.
crop() { # crop SHOT NAME
  convert "$shots/$1.png" -crop 1400x860+102+70 +repage -strip "$dest/$2.png"
  echo "$dest/$2.png"
}

crop open-annotate code
crop diff-lib diff
crop pull-overview pull
crop docs-question question
crop tour-step1 tour
crop docs-findings findings
crop patch-proposed patch
crop session-message message
crop docs-vim vim
crop docs-conflicts conflicts
crop docs-wand conflicts-wand
crop settings-dark dark
