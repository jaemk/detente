#!/usr/bin/env bash
#
# Acceptance suite: runs the real app on its own virtual X display, drives it with commands
# (`detente send`) and keystrokes, checks outcomes, and saves screenshots for review. Linux
# only; needs the packages in .claude/skills/gui/SKILL.md. Nothing reaches GitHub.
#
# Usage: scripts/acceptance.sh [SCENARIO...]   (default: all)
# Scenarios: open diff staging graph pull list question tour findings patch tests settings session
# agent docs
#
# Writes local/acceptance/: report.md (each screenshot and what it should show), the
# screenshots, and each scenario's app log. Exits 1 when a check fails.
#
set -euo pipefail

root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$root"

out="$root/local/acceptance"
rm -rf "$out"
mkdir -p "$out"
export GUI_STATE="$out/state" GUI_DISPLAY=${ACCEPTANCE_DISPLAY:-:98} GUI_OFFLINE=1
export DISPLAY=$GUI_DISPLAY
# The suite's own settings file, so the user's does not change what it shows, pinned to the
# light theme so shots do not follow the display's appearance. No language servers: the
# fixture is inside detente's own workspace, which rust-analyzer would index for each scenario.
# It is where the user's is in a home of the suite's own, as the settings tab shows its path.
export GUI_HOME="$out/home"
export DETENTE_CONFIG="$GUI_HOME/.config/detente/config.toml"
mkdir -p "$GUI_HOME/.config/detente"
settings() { printf "$1"'\n[lsp]\nenabled = false\n[update]\ncheck = false\n' >"$DETENTE_CONFIG"; }
settings_light() { settings 'theme = "light"\n'; }
settings_light
gui() { bash "$root/scripts/gui.sh" "$@"; }

failed=0
report="$out/report.md"
echo "# Acceptance run" >"$report"

check() { # check DESCRIPTION JSON JQ_FILTER
  if jq -e "$3" >/dev/null <<<"$2"; then
    echo "  ok: $1"
  else
    echo "  FAILED: $1"
    echo "    filter: $3"
    echo "    got: $2"
    failed=1
  fi
}

# Waits up to 10s for a command's answer to be as said, then checks that it is.
answers() { # answers DESCRIPTION COMMAND JQ_FILTER
  local r=null
  for _ in $(seq 50); do
    r=$(gui send "$2")
    jq -e "$3" >/dev/null <<<"$r" && break
    sleep 0.2
  done
  check "$1" "$r" "$3"
}

reaches() { # reaches DESCRIPTION JQ_FILTER, of the layout
  answers "$1" '{"command":"get_layout"}' "$2"
}

shot() { # shot NAME WHAT_IT_SHOULD_SHOW
  local name="$scenario-$1.png" taken
  # Windows open, and the files sidebar lists the work tree, after a command answers: let the
  # window draw them first.
  settle
  sleep 0.3
  taken=$(gui shot "$scenario-$1")
  mv "$GUI_STATE/$name" "$out/$name"
  echo "- \`$name\`: $2" >>"$report"
  echo "  shot: local/acceptance/$name${taken#*.png}"
}

# Clicks in the app window's editor area: without a window manager, keys reach the app only
# after a click (moving the pointer is not enough). Not before the view is drawn: what is there
# until then is the start page, with links.
focus() {
  local id
  id=$(xdotool search --classname detente | tail -1)
  # The empty end of the menu bar, which gives the window the keys and makes it draw.
  xdotool mousemove --window "$id" 1200 12 click 1
  sleep 1
  xdotool mousemove --window "$id" 900 600 click 1
  sleep 0.3
}

# Waits until the app took the keys and clicks sent before: it answers a command only then. On a
# busy machine that can take seconds.
settle() { gui send '{"command":"get_layout"}' >/dev/null; sleep 0.3; }

key() { gui key "$@"; settle; }
click() { gui click "$@"; settle; }
typed() { gui type "$@"; settle; }

# A repository where branch `fix` changes src/lib.rs and adds src/new.rs, and `main` then
# moves on.
repo="$out/repo"
git_() {
  GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 \
    git -c user.name=acceptance -c user.email=acceptance@example.com -C "$repo" "$@"
}
make_repo() {
  mkdir -p "$repo/src"
  git_ init -q -b main
  {
    echo "//! A small library."
    echo
    for i in $(seq 1 30); do
      echo "pub fn f$i(x: u32) -> u32 {"
      echo "    x + $i"
      echo "}"
      echo
    done
  } >"$repo/src/lib.rs"
  printf '# fixture\n\nA repository for the acceptance suite.\n' >"$repo/README.md"
  git_ add .
  git_ commit -qm "start"
  fork=$(git_ rev-parse HEAD)
  git_ checkout -q -b fix
  sed -i 's/    x + 3$/    x * 3/; s/    x + 20$/    x.saturating_add(20)/' "$repo/src/lib.rs"
  printf 'pub fn new() -> u32 {\n    42\n}\n' >"$repo/src/new.rs"
  git_ add .
  git_ commit -qm "fix"
  head=$(git_ rev-parse HEAD)
  git_ checkout -q main
  printf 'notes\n' >"$repo/NOTES.md"
  git_ add .
  git_ commit -qm "notes"
  tip=$(git_ rev-parse HEAD)
  git_ checkout -q fix
}

scenario_open() {
  local r
  r=$(gui send "$(jq -nc --arg repo "$repo" \
    '{command:"open", repo:$repo, path:"src/lib.rs", lines:{start:9, end:12}}')")
  check "open answers with a view and a highlight" "$r" \
    '.outcome == "opened" and .view == 1 and .highlight == 1'
  r=$(gui send '{"command":"get_layout"}')
  check "the layout has the file" "$r" '.views[0].path == "src/lib.rs"'
  r=$(gui send '{"command":"highlight","view":1,"lines":{"start":77,"end":80},"style":"warning"}')
  check "highlight answers with its id" "$r" '.outcome == "highlighted" and .highlight == 2'
  sleep 0.3
  shot file "src/lib.rs in one tab, lines 9-12 (f3) highlighted and in view, the status bar ending in 'Ln 1, Col 1', 'Rust', 'LF', the band across the editor's whole width (line numbers included), not only under the text; the side panel, holding only the activity, is a narrow strip on the right with a '<' button at its top"
  # Shown by its button, the panel lists both.
  click 1486 112
  click 1250 165
  shot highlight "the side panel is shown, and clicking lib.rs:77-80 in it scrolled to f20, its lines banded in the warning color across the editor's whole width, the cursor on line 77"
  r=$(gui send '{"command":"annotate","view":1,"lines":{"start":78,"end":78},"note":"Returns the **sum** of `f19` and one"}')
  check "annotate answers with its id" "$r" '.outcome == "highlighted" and .highlight == 3'
  sleep 0.3
  shot annotate "line 78 banded in the info color across the editor's whole width; right below it, between lines 78 and 79, a note with '78' and 'Returns the sum of f19 and one' (sum in bold, f19 as code) beside an info-colored bar, and line 79 moved down to make room; no notes strip below the editor"
  click 1151 112
  r=$(gui send "$(jq -nc --arg repo "$repo" '{command:"open", repo:$repo, path:"missing.rs"}')" 2>&1 || true)
  check "a missing file is refused" "\"$r\"" 'test("missing.rs")'
  # References to u32 (on line 3 of src/lib.rs, which src/new.rs also has) in the picker.
  focus
  key ctrl+Home Down Down End ctrl+Left ctrl+Left shift+F12
  sleep 1
  shot references "over the top of the editor (the code does not move), a shadowed box about 60% of its height titled '61 references to u32' with lib.rs, a file icon before it and src after it, as a bold heading with its count (src/new.rs is further down, out of view: the list scrolls inside the box and nothing is drawn below it), the lines of each under it indented, in the code font, with their numbers right-aligned (line:column, e.g. 3:14 and 3:22, where a line holds u32 twice), the first row highlighted; to its right, over half the box, a numbered preview in syntax colors of the lines around the highlighted row, the row's own line filled"
  key Escape
  # The file tree on the left: src open (it holds the shown file), collapsed to a strip by the key.
  shot file-tree "on the left, a 'Files' panel with Expand, Collapse, Refresh and '<': 'v src/' with lib.rs (filled, the shown file) and new.rs indented under it, then the repository's other files; the code view takes the rest"
  key ctrl+b
  sleep 0.3
  shot file-tree-collapsed "the file tree is only a narrow strip with a '>' button on the left; the code view is wider"
  key ctrl+b
  reaches "the side panel is hidden, with only the activity" '.side == {section: "activity", hidden: true}'
  # Search everywhere: lines holding what is typed, and files whose path does, in the picker.
  focus
  key ctrl+shift+F
  typed "new"
  sleep 1
  shot find "over the top of the editor (the code does not move), a shadowed box titled '1 file named, 1 line in 1 file' with a box holding 'new' under it, three icon buttons (Aa, ab underlined, .*), and, after 'in', an empty one saying 'src, *.rs, !*.snap'; a 'File names' heading with new.rs and src after it, then a heading for new.rs in src with its line under it, the first row highlighted; to its right a numbered preview of the highlighted row's lines in syntax colors"
  key Escape
  click 1486 112
  reaches "its button shows the side panel" '.side == {section: "activity"}'
  shot side-shown "the side panel is shown: a '>' at the top of a strip down its left edge, level with 'Activity 3', the panel's lines to its right; no tabs over them (the activity is its only section)"
  click 1151 112
  reaches "its button hides the side panel" '.side.hidden'
  shot side-hidden "the side panel is only a narrow strip on the right with a '<' button at its top, level with where '>' was; the code view is wider"
}

scenario_diff() {
  local r
  r=$(gui send "$(jq -nc --arg repo "$repo" --arg base "$fork" --arg rev "$head" \
    '{command:"open_diff", repo:$repo, base:$base, rev:$rev}')")
  check "open_diff answers with a view" "$r" '.outcome == "opened"'
  r=$(gui send '{"command":"get_layout"}')
  check "the diff shows the first changed file" "$r" \
    '.views[0].path == "src/lib.rs" and .views[0].base != null'
  shot lib "diff of src/lib.rs in a monospace font with old and new line number columns (removed lines have only the old, added only the new); two hunks (f3, f20), removed lines red, added green; the cursor's row outlined; the folds between them say how many lines and the declaration they end in ('8 unchanged lines  pub fn f2(x: u32) -> u32 {'), the 61-line fold with up and down arrows left of its label and the last fold with only a down arrow; the status bar has Comment at the left and at the right '^ file 1 of 2 v', 'Ln 12, Col 1' in red, '(removed)', 'Rust', 'LF'; the left column, with Changes selected over it (Files beside), lists lib.rs and new.rs (src) with their counts; no second file list beside the rows"
  focus
  key F7
  sleep 0.5
  shot next-change "F7 scrolled to the f20 hunk: lines 75-79 above it at the top, removed old line 80 outlined, added new line 80 below"
  # Find in the shown file: each match filled, the cursor on the first from it.
  key ctrl+f
  typed "x + 2"
  key Return
  sleep 0.5
  shot diff-find "a bar under the path bar with a box holding 'x + 2', '3 of 11' beside it, up and down arrows, and a close button at the right; enter went from removed line 80 (x + 20, its 'x + 2' filled grey) to line 84 (x + 21), its fold opened, the row outlined and its 'x + 2' filled in the selection color; the lines below (x + 22 ...) have theirs filled grey"
  key Escape
  key F8
  reaches "F8 shows the next file" '.views[0].path == "src/new.rs"'
  shot new "diff of src/new.rs, all added; src/new.rs selected in the file list"
  click 588 142
  sleep 0.5
  shot tree "Tree checked: the file list shows 'v src/' with lib.rs and new.rs indented under it, new.rs selected"
}

# Waits up to 10s for what is staged in `staging`'s repository to be the changed lines said.
staged_is() { # staged_is DESCRIPTION LINES
  local r
  for _ in $(seq 50); do
    r=$(staging_git diff --cached -U0 | grep '^[-+] ' || true)
    [ "$r" = "$2" ] && break
    sleep 0.2
  done
  check "$1" "$(jq -nc --arg got "$r" --arg want "$2" '{got: $got, want: $want}')" '.got == .want'
}

staging_git() {
  GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 git -C "$out/staging" "$@"
}

scenario_staging() {
  local r own="$out/staging"
  # A copy, so the work tree of the other scenarios stays as it is.
  cp -r "$repo" "$own"
  staging_git config user.name acceptance
  staging_git config user.email acceptance@example.com
  staging_git config commit.gpgsign false
  sed -i 's/    x + 5$/    x * 5/; s/    x + 9$/    x * 9/' "$own/src/lib.rs"
  printf 'later\n' >"$own/TODO.md"
  r=$(gui send "$(jq -nc --arg repo "$own" '{command:"open_diff", repo:$repo}')")
  check "open_diff answers with a view" "$r" '.outcome == "opened"'
  # Drawn before it is clicked: a click on a window not drawn yet does not give it the keys.
  shot opened "diff of TODO.md, one line added; the list at the left has TODO.md and lib.rs (src), each with an empty box, and an empty box over it; the message box and a pale 'Commit' button under it"
  focus
  key F8
  reaches "F8 shows src/lib.rs" '.views[0].path == "src/lib.rs"'
  key alt+i
  staged_is "alt-i stages the change at the cursor" "$(printf '%s\n' '-    x + 5' '+    x * 5')"
  shot part "diff of src/lib.rs: ticks beside the numbers of the removed and added lines of f5, none at f9; in the list at the left lib.rs's box is dashed and TODO.md's empty; under the list a message box, Amend and Sign off unticked, and a pale button 'Commit 1 file'"
  key F7
  key alt+BackSpace
  shot discard "over the diff, a question whether to discard changed lines of src/lib.rs, with Discard and Cancel; the diff under it still has f9's change"
  check "nothing is discarded unasked" "$(grep -c 'x \* 9' "$own/src/lib.rs")" '. == 1'
  key alt+m
  typed "multiply in f5"
  sleep 0.5
  shot message "'multiply in f5' in the message box under the list, the button 'Commit 1 file' now filled"
  key ctrl+Return
  for _ in $(seq 50); do
    r=$(staging_git log -1 --format=%s)
    [ "$r" = "multiply in f5" ] && break
    sleep 0.2
  done
  check "ctrl-enter commits what is staged" "\"$r\"" '. == "multiply in f5"'
  staged_is "nothing is staged any more" ""
  sleep 2
  shot committed "a notice that the commit was made over the diff of src/lib.rs, which has only f9's change left; the message box is empty, and TODO.md is still listed with an empty box"
}

scenario_graph() {
  local r own="$out/graph"
  cp -r "$repo" "$own"
  graph_git() { git -C "$own" -c user.name=acceptance -c user.email=acceptance@example.com -c commit.gpgsign=false "$@"; }
  # What the app commits as when it rebases.
  graph_git config user.name acceptance
  graph_git config user.email acceptance@example.com
  graph_git config commit.gpgsign false
  graph_git stash -q -u || true
  graph_git switch -qc main-line
  graph_git switch -qc topic
  graph_git commit -q --allow-empty -m "start the topic"
  graph_git commit -q --allow-empty -m "finish the topic"
  graph_git switch -q main-line
  graph_git commit -q --allow-empty -m "work beside the topic"
  graph_git merge -q --no-ff -m "merge the topic" topic
  graph_git tag v9
  graph_git switch -qc later
  graph_git commit -q --allow-empty -m "go on elsewhere"
  graph_git switch -q main-line
  r=$(gui send "$(jq -nc --arg repo "$own" '{command:"open", repo:$repo, path:"src/lib.rs"}')")
  check "open answers with a view" "$r" '.outcome == "opened"'
  shot opened "src/lib.rs in a code view"
  focus
  key ctrl+alt+g
  reaches "ctrl-alt-g shows the commit graph" '[.views[].path] | index("commit graph") != null'
  sleep 1
  shot graph "a tab of commits: 'go on elsewhere' (later) at the top, 'merge the topic' (dimmed) under it with main-line in bold and the tag v9, and the lines parting into two lanes, the topic's two commits in one and 'work beside the topic' in the other, joined again below; each row with author, date, and hash"
  key Down
  key Return
  sleep 1
  shot empty "the graph with the second commit selected, and a notice that it changed nothing, with its short hash"
  gui send "$(jq -nc --arg repo "$own" --arg rev "$head" \
    '{command:"open_diff", repo:$repo, path:"src/lib.rs", base:"\($rev)^", rev:$rev}')" >/dev/null
  sleep 1
  shot commit_bar "the diff of src/lib.rs in one commit: over it a bar with an up and a down arrow, the short hash, 'fix', the author, 'just now' or its age, Whole commit, and a pull request button"
  key shift+F4
  sleep 1
  shot commit_before "the same bar over the commit before that changed src/lib.rs, 'start', whose lines are all added"
  # Of the branch at the tip of the topic, which has no merges.
  graph_git switch -q topic
  graph_git update-ref refs/remotes/origin/HEAD topic~2
  graph_git commit -q --allow-empty -m "one more"
  gui send "$(jq -nc --arg repo "$own" '{command:"open", repo:$repo, path:"README.md"}')" >/dev/null
  key ctrl+shift+p
  typed "interactive rebase"
  sleep 0.5
  key Return
  sleep 1
  key Down
  key s
  key Down
  key r
  sleep 0.5
  shot rebase "three commits, oldest first: 'pick start the topic', 'squash finish the topic' (indented, yellow), and 'one more' selected, with its message in a box at the foot, Cancel and Reword over it; Cancel and a filled Rebase button at the top right"
  typed "and "
  key ctrl+Return
  key ctrl+Return
  for _ in $(seq 50); do
    r=$(graph_git log -1 --format=%s topic | jq -R .)
    jq -e 'test("and ")' >/dev/null <<<"$r" && break
    sleep 0.2
  done
  check "the rebase rewords the last commit" "$r" 'test("and ") and test("one more")'
  r=$(graph_git rev-list --count refs/remotes/origin/HEAD..HEAD)
  check "the rebase joins the first two" "$r" '. == 2'
}

scenario_pull() {
  local pull r
  pull=$(jq -nc --arg base "$tip" --arg head "$head" '{
    id: "PR_acceptance", repository: {owner: "acceptance", name: "fixture"}, number: 7,
    title: "Fix f3 and f20, add new", body: "Changes **two** functions.\n\n- `f3` multiplies\n- `f20` saturates",
    url: "https://github.com/acceptance/fixture/pull/7", state: "open", draft: false,
    author: "someone", base_ref: "main", head_ref: "fix", base_oid: $base, head_oid: $head,
    additions: 5, deletions: 2,
    files: [
      {path: "src/lib.rs", additions: 2, deletions: 2, viewed: "viewed"},
      {path: "src/new.rs", additions: 3, deletions: 0, viewed: "dismissed"}
    ],
    threads: [
      {id: "T1", path: "src/lib.rs", side: "right", line: 12, start_line: null, original_line: 12,
       resolved: false, outdated: false, comments: [
        {id: "C1", author: "reviewer", body: "Why **multiply** here?", created_at: "2026-12-01T00:00:00Z", url: "u"},
        {id: "C2", author: "someone", body: "`f3` should scale.", created_at: "2026-12-02T00:00:00Z", url: "u"}]},
      {id: "T2", path: "src/lib.rs", side: "left", line: 80, start_line: 79, original_line: 80,
       resolved: true, outdated: false, comments: [
        {id: "C3", author: "reviewer", body: "Overflows.", created_at: "2026-12-01T00:00:00Z", url: "u"}]},
      {id: "T3", path: "src/lib.rs", side: "right", line: null, start_line: null, original_line: 5,
       resolved: false, outdated: true, comments: [
        {id: "C4", author: null, body: "Typo.", created_at: "2026-12-01T00:00:00Z", url: "u"}]}
    ],
    labels: [{name: "bug", color: "d73a4a"}, {name: "needs review", color: "0e8a16"}],
    reviewers: [{name: "reviewer", state: "changes_requested"}, {name: "ann (Ann Lee)", state: "approved"},
      {name: "core", state: null}],
    checks_state: "failure", merge_state: "conflicts", merge_methods: ["rebase", "squash"],
    checks: [{name: "test", state: "failure", url: null}, {name: "lint", state: "success", url: null}],
    timeline: [
      {at: "2026-12-01T00:00:00Z", actor: "someone", kind: "commit", oid: $head, headline: "fix f3 and f20, add new"},
      {at: "2026-12-01T01:00:00Z", actor: "someone", kind: "review_requested", reviewer: "reviewer"},
      {at: "2026-12-01T02:00:00Z", actor: "reviewer", kind: "review", id: "R1", state: "changes_requested", body: "See the **f3** thread.", url: "u"},
      {at: "2026-12-01T03:00:00Z", actor: "someone", kind: "comment", id: "IC1", body: "Answered there.", url: "u"},
      {at: "2026-12-01T04:00:00Z", actor: "someone", kind: "labeled", label: "needs review"}
    ]}')
  r=$(gui send "$(jq -nc --arg repo "$repo" --arg base "$fork" --argjson pull "$pull" \
    '{command:"open_pr", repo:$repo, pull:$pull, base:$base}')")
  check "open_pr answers with a view" "$r" '.outcome == "opened"'
  r=$(gui send '{"command":"get_layout"}')
  check "the pull request diffs from the merge base" "$r" \
    ".views[0].base == \"$fork\" and .views[0].rev == \"$head\""
  reaches "the conversation is beside it" '.side.section == "conversation" and (.side.hidden | not)'
  shot overview "header: 'open #7 Fix f3 and f20, add new', with an 'open' chip, a green chip with a check, an avatar, and 'ann', and a red one with a cross, an avatar, and 'reviewer', then a red 'conflicts' chip with a warning sign before the number, then under it 'someone', chips 'fix' -> 'main', '1 commit', '2 files +5 -2', and on the right icon buttons (threads '2/3' with up and down arrows, conversation '5' shown as selected, refresh, GitHub) and a filled Review; the diff starts right under the header; the side panel on the right has tabs Conversation (selected) and Activity, and the conversation leads with a Description card (bold and a list) above Checks; NOTES.md not listed; over the file list '1 / 2 viewed' and a bar a bit over half filled; lib.rs (src) with a yellow comment icon and 2, +2 -2, and a green check, new.rs (src) +3 with a dot for changed since viewed; Viewed with a green check at the right of the diff's heading; on the ruler right of the rows a yellow dot by the first change and a grey one by the second; right under new line 12 ('x * 3'), the 'line 12' thread (reviewer, then someone); the cursor outlines the removed old line 12"
  # The docs' picture is without the Details card's error, as nothing reaches GitHub here.
  click 1194 419
  shot docs "as overview, with the Details card folded to its heading, no red text in it, and the Timeline's first events under Threads"
  click 1194 419
  click 775 440
  sleep 0.5
  shot thread "clicking the thread put the cursor on the added line 'x * 3' (status 'line 12 added', the number green; row outlined), and the thread is outlined and filled: a 'line 12' heading, each comment under an avatar, bold name, and muted date (2026-11-30, 2026-12-01), a rule between them, and Reply and Resolve with icons"
  click 476 541
  sleep 0.5
  typed "Scaling is the point."
  sleep 0.5
  shot reply "the thread's Reply opened a box under its comments holding 'Scaling is the point.', with Reply now (primary), Add to review, Cancel, and Resolve"
  click 482 648
  sleep 1
  shot reply-refused "Send failed offline: the box still holds the text and the header shows 'could not reply: no GitHub token' in red with a Sign In button"
  # The added line 12, which gives the diff the keys.
  click 680 344
  key alt+v
  sleep 1
  shot refused "src/lib.rs checked again (GitHub refused), header shows 'src/lib.rs: no GitHub token' in red with a Sign In button (the reply box still open)"
  key shift+Up
  key alt+c
  sleep 0.5
  typed "Is 3 right?"
  sleep 0.5
  shot draft "shift-up selected the removed and added line 12 (both rows filled with the selection color); alt-c opened a box under the line 12 thread: 'new comment on line 12', holding 'Is 3 right?', with Comment now (primary), Start a review, Suggest, and Cancel; status bar has a Comment button with an icon, and up and down buttons around 'file 1 of 2'"
  click 1104 168
  sleep 0.5
  typed "Mostly fine."
  sleep 0.5
  shot review "the header's Review opened a panel under the header: a summary box holding 'Mostly fine.', then Comment (primary), Approve, Request changes, and Cancel (no Discard: nothing is pending)"
  click 635 289
  sleep 0.3
  shot conversation "the conversation, open since the pull request opened, in the side panel (tabs Conversation, selected, and Activity), from its left edge to its right (no strip with a hide button): the Description card, then Checks with 'failure' in a red chip, then test (a red x icon, 'failure') and lint (a green check icon, 'success'); Reviewers, each with an avatar: reviewer 'changes requested' (red chip), ann 'approved' (green chip), and core 'requested' (gray chip); Labels bug (red) and needs review (green); Details with 'no GitHub token' in red, Sign In to GitHub..., and Try Again; Threads '2 open of 3' with Unresolved only, then src/lib.rs:12 ('2 comments', 'open' in a green chip; an R avatar then 'Why multiply here?', without the Markdown stars), src/lib.rs:80 ('1 comment', 'resolved', dimmed), src/lib.rs:5 ('1 comment', 'outdated' in a yellow chip; a G avatar then 'Typo.'); the heading Timeline below them; a comment box with Comment at the bottom"
  # Line 12 in the diff, clear of the conversation panel.
  click 680 344
  key F7
  sleep 0.5
  shot resolved "F7 moved to the f20 change (old lines 79-80); under it the resolved thread is one dimmed line: 'old lines 79-80', 'resolved', 'reviewer', '1 comment' (cut short with ... when narrow), and a show button on the right"
  # The card over the threads, folded so that the timeline is in view.
  click 1190 520
  sleep 0.3
  click 1230 625
  sleep 0.5
  shot thread-link "clicking the resolved src/lib.rs:80 thread in the conversation's Threads opened it there in a card: 'src/lib.rs:80', '1 comment', 'resolved', then 'reviewer 2026-12-01', 'Overflows.', Go to code, Reply, and Unresolve; the diff did not move (the thread under line 80 is still one line with Show)"
  click 1203 717
  sleep 0.5
  shot thread-go "Go to code put the cursor on line 79 and expanded the thread under it in full (with a hide button, and Unresolve)"
  click 1440 562
  sleep 0.5
  shot thread-filter "Unresolved only (now Show all) left src/lib.rs:12 (open) and src/lib.rs:5 (outdated, 'Typo.' after a G avatar) in Threads, still '2 open of 3'"
  click 311 131
  sleep 0.5
  shot unviewed "with Unviewed checked (the crossed eye over the 'Filter: path, *.rs, !test' box in the left column) the file list holds only src/new.rs; src/lib.rs (viewed) is left out but still shown"
  click 1300 710
  sleep 0.5
  shot commit "clicking the timeline's commit limited the diff to it: the header shows 'commit 1 of 1: <oid> fix f3 and f20, add new' in amber with All changes, the commit (the author's avatar, 'fix f3 and f20, add new', its hash, and '23d ago' or older, in a line) is marked in the Timeline, over 'someone requested a review from reviewer' led by an icon; as it is the newest commit the thread under new line 12 still shows, with Comment and Comment on file, and the resolved one on old lines 79-80 does not"
  # The header's Threads button, left of Conversation (which is open and takes its place).
  click 865 168
  reaches "the header's button shows the threads" '.side.section == "threads"'
  shot threads "the header's threads button (now selected) replaced the conversation in the side panel (its tabs now Threads, selected, and Activity) with a panel of only the threads: a bold 'Threads' heading, '2 open of 3', Resolve outdated, Show all (the filter is still on), then under a 'src/lib.rs 2' heading src/lib.rs:12 (open) and src/lib.rs:5 (outdated, so last); no checks, reviewers, or timeline"
  click 1045 168
  sleep 0.5
  shot actions "the header's Actions opened a panel under it: a line with how it stands, the last part a red cross and 'conflicts with main', and an x at the right; then a row named Merge with Resolve conflicts (filled), Rebase 1 commit and merge and Squash 1 commit and merge (both greyed out, no Merge 1 commit), one named Pull request ending in Close, and one named Local with Check out fix, Start language server, and Run tests"
  # A line of the diff, which gives it the keys.
  click 680 420
  key a
  sleep 0.5
  shot approve "a on the diff closed that row and opened the review box, still holding 'Mostly fine.', with Approve filled, between Comment and Request changes (no Approve and merge 1 commit: it conflicts)"
}

# The pull request list on keys: offline it lists the recently viewed, which gui.sh keeps in
# its state directory, for a repository with a github.com remote.
scenario_list() {
  local r
  git_ remote add origin https://github.com/acceptance/fixture.git
  jq -n '[range(1; 31) | {repository: "acceptance/fixture", number: ., title: "Change \(.)",
    author: "someone", draft: false, url: "u"}]' >"$GUI_STATE/recent.json"
  r=$(gui send "$(jq -nc --arg repo "$repo" '{command:"open", repo:$repo, path:"src/lib.rs"}')")
  check "open shows the file" "$r" '.outcome == "opened"'
  focus
  key ctrl+alt+p
  reaches "the list is in front" '.side.section == "pull_requests" and (.side.hidden | not)'
  key Down Down
  reaches "the keys are at the second row" '.side.row == "#2 Change 2"'
  shot list-keys "the side panel lists pull requests: 'no GitHub token' in red with a Sign In button, Review requested and Mine with 'not read', then Recently viewed 30 with #1 Change 1 to the bottom of the panel; the second row (#2 Change 2) has a ring around it"
  for _ in $(seq 24); do key Down; done
  reaches "the keys are at the row 24 below" '.side.row == "#26 Change 26"'
  shot list-scrolled "the list scrolled so the ringed row #26 Change 26 is whole above the panel's bottom edge, with a small gap under it, the heading out of view above"
  git_ remote remove origin
}

scenario_question() {
  local r q
  r=$(gui send "$(jq -nc --arg repo "$repo" '{command:"ask", question:{
    text: "Which **function** should change?",
    options: [
      {label: "f3", anchor: {repo:$repo, path:"src/lib.rs", lines:{start:11, end:13}}},
      {label: "f20", anchor: {repo:$repo, path:"src/lib.rs", lines:{start:79, end:81}}}
    ], free_text: true}}')")
  check "ask answers with a question id" "$r" '.outcome == "asked"'
  q=$(jq -r .question <<<"$r")
  r=$(gui send "{\"command\":\"get_answer\",\"question\":$q}")
  check "the question is pending" "$r" '.status == "pending"'
  reaches "the question is in front" '.side.section == "question"'
  shot asked "side panel: 'Which function should change?' (function bold), options f3 and f20 each after an empty round radio, a text box, Answer and Dismiss"
  # An await is held until the question settles; other requests are answered meanwhile.
  gui send "{\"command\":\"await\",\"check\":{\"command\":\"get_answer\",\"question\":$q},\"timeout_ms\":20000}" \
    >"$out/await.json" &
  local waiting=$!
  sleep 0.5
  r=$(gui send '{"command":"ping"}')
  check "a request is answered while an await is held" "$r" '.outcome == "pong"'
  r=$(gui send "{\"command\":\"cancel_question\",\"question\":$q}")
  check "cancelling it answers cancelled" "$r" '.status == "cancelled"'
  wait "$waiting"
  check "the await answers once the question is cancelled" "$(<"$out/await.json")" '.status == "cancelled"'
  reaches "the question is gone" '.side.section != "question"'
  shot cancelled "the question panel is gone"
}

scenario_tour() {
  local r t
  r=$(gui send "$(jq -nc --arg repo "$repo" --arg base "$fork" --arg rev "$head" '{command:"tour", steps:[
    {note:"First, `f3` now **multiplies**.", repo:$repo, path:"src/lib.rs", rev:$rev, base:$base, diff:true, lines:{start:11, end:13},
     highlights:[{lines:{start:12, end:12}, note:"Was `+`."}]},
    {note:"Then the new module.", repo:$repo, path:"src/new.rs", rev:$rev, base:$base, diff:true}
  ]}')")
  check "tour answers with a tour id" "$r" '.outcome == "tour_started"'
  t=$(jq -r .tour <<<"$r")
  reaches "the first step's lines are shown" '.side.section == "tour" and .views[0].path == "src/lib.rs"'
  shot step1 "tour panel, a bold 'Tour' and 'Step 1 of 2' with a caret over a line in two parts (the first dark, the second grey), with the note (code and bold), and under a rule Agree/Dismiss, comment box, Back/Next; the diff of src/lib.rs at f3, the added line 12 'x * 3' filled teal (blue over its green) with a '1' badge by its number, and a note 'Was +.' under it; the panel lists 'line 12: Was +.'"
  focus
  key F9
  answers "F9 moves to the second step" "{\"command\":\"get_tour\",\"tour\":$t}" \
    '.step == 1 and .status == "pending"'
  reaches "the second step's file is shown" '[.views[].path] | index("src/new.rs") != null'
  shot step2 "tour panel 'Step 2 of 2', Done instead of Next; the diff of src/new.rs"
}

scenario_findings() {
  local r
  r=$(gui send "$(jq -nc --arg repo "$repo" '{command:"add_findings", findings:[
    {severity:"low", title:"Name is vague", body:"`f20` says nothing.", repo:$repo, path:"src/lib.rs", lines:{start:79, end:81}},
    {severity:"high", title:"Overflow", body:"`x + 3` can **overflow**.", repo:$repo, path:"src/lib.rs", lines:{start:11, end:13}}
  ]}')")
  check "add_findings answers with both" "$r" '.outcome == "findings" and (.findings | length) == 2'
  r=$(gui send '{"command":"list_findings"}')
  check "both are open" "$r" '[.findings[].status] == ["open", "open"]'
  reaches "the findings are in front" '.side.section == "findings"'
  shot list "findings panel: a bold 'Findings', '0 of 2 chosen', All and None over the chips '1 high' (red) and '1 low' (grey), then 'Overflow' above 'Name is vague', each with its severity as a chip before its place, and with an unticked checkbox at its left"
  # Window coordinates of Overflow's checkbox, then of its title.
  local id
  id=$(xdotool search --classname detente | tail -1)
  xdotool mousemove --window "$id" 1087 95 click 1
  answers "ticking Overflow's box chooses it (accepted), oldest first" '{"command":"list_findings"}' \
    '[.findings[].status] == ["open", "accepted"]'
  xdotool mousemove --window "$id" 1180 97 click 1
  sleep 0.4
  r=$(gui send '{"command":"list_findings"}')
  check "clicking its title selects it, still chosen" "$r" '[.findings[].status] == ["open", "accepted"]'
  shot chosen "'1 of 2 chosen'; Overflow ticked and selected, below it its body ('x + 3' can overflow, bold), a 'Not an issue' button, and a box 'Note for the agent (and the review)'; under the list and a rule 'Ask the agent to fix 1' (filled) and 'Tour the open findings'; src/lib.rs shown at lines 11-13"
}

scenario_patch() {
  local r p patch
  patch=$'diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -11,3 +11,3 @@\n pub fn f3(x: u32) -> u32 {\n-    x * 3\n+    x.saturating_mul(3)\n }\n'
  r=$(gui send "$(jq -nc --arg repo "$repo" --arg patch "$patch" \
    '{command:"propose_patch", repo:$repo, patch:$patch, title:"Saturate f3"}')")
  check "propose_patch answers with a proposal" "$r" '.outcome == "proposed"'
  p=$(jq -r .proposal <<<"$r")
  reaches "the patch is in front" '.side.section == "patch"'
  shot proposed "side panel 'Proposed patch' with 'Saturate f3', '1 file', Accept, Reject, Show; the diff of src/lib.rs replaces 'x * 3' with 'x.saturating_mul(3)'"
  r=$(gui send "{\"command\":\"cancel_proposal\",\"proposal\":$p}")
  check "cancelling it answers cancelled" "$r" '.status == "cancelled"'
  check "the work tree is unchanged" "\"$(grep -c 'x \* 3' "$repo/src/lib.rs")\"" '. == "1"'
}

# A repository of Python with a program that answers as pytest does, one of its tests failing.
make_shop() { # make_shop DIR
  mkdir -p "$1/tools"
  cat >"$1/tools/pytest" <<'PYTEST'
case "$*" in
*::test_total*) dots=. ;;
*::*) dots=F ;;
*) dots=..F ;;
esac
echo "============================= test session starts =============================="
echo "collected ${#dots} items"
echo
printf 'test_shop.py %-60s[100%%]\n\n' "$dots"
if [ "$dots" = . ]; then
  echo "============================== 1 passed in 0.01s ==============================="
  exit
fi
cat <<'WHY'
=================================== FAILURES ===================================
________________________________ test_discount _________________________________

    def test_discount():
>       assert total([10, 10], off=2) == 18
E       assert 20 == 18

test_shop.py:13: AssertionError
=========================== short test summary info ============================
FAILED test_shop.py::test_discount - assert 20 == 18
WHY
[ "$dots" = F ] || passed=", 2 passed"
echo "========================= 1 failed$passed in 0.02s =========================="
exit 1
PYTEST
  cat >"$1/shop.py" <<'CODE'
def total(prices, off=0):
    """What the prices come to."""
    return sum(prices)
CODE
  cat >"$1/test_shop.py" <<'CODE'
from shop import total


def test_nothing():
    assert total([]) == 0


def test_total():
    assert total([2, 3]) == 5


def test_discount():
    assert total([10, 10], off=2) == 18
CODE
  git -C "$1" init -q -b main
}

scenario_tests() {
  local r own="$out/shop"
  make_shop "$own"
  settings 'theme = "light"\n[tests]\ncommand = "sh tools/pytest"\n'
  sleep 1.5
  r=$(gui send "$(jq -nc --arg repo "$own" '{command:"open", repo:$repo, path:"test_shop.py"}')")
  check "open opens the tests" "$r" '.outcome == "opened"'
  shot marks "test_shop.py with a small gray triangle left of the line numbers 4, 8, and 12, where a test starts"
  focus
  key ctrl+Home Down Down Down Down Down Down Down
  key ctrl+shift+R
  sleep 2
  shot one "a tab 'Tests: shop' with a green icon: 'sh tools/pytest' in the command box, a dark 'Run again' and a pale 'Run all' beside it, under it '1 passed in' some time, 'in the work tree, only test_total', and the output, its last line green"
  key ctrl+shift+P
  typed "run tests"
  sleep 0.5
  key Return
  sleep 2
  shot all "the same tab with a red icon and no 'Run again': 'Run failed' and a dark 'Run' instead, '1 failed, 2 passed in' some time, 'in the work tree', test_shop.py::test_discount listed under it with a red cross, and in the output test_shop.py:13 underlined as a link on a filled line"
  key Return
  sleep 1
  reaches "enter opens the failure's file" '.focused == 1'
  shot failure "test_shop.py with the cursor on line 13, the assert of test_discount"
  settings_light
}

scenario_settings() {
  local r
  r=$(gui send "$(jq -nc --arg repo "$repo" --arg base "$fork" --arg rev "$head" \
    '{command:"open_diff", repo:$repo, base:$base, rev:$rev}')")
  check "open_diff opens a view" "$r" '.outcome == "opened"'
  r=$(gui send '{"command":"raise"}')
  check "raise raises by default" "$r" '.outcome == "raised" and .raised == true'
  settings 'theme = "dark"\nraise = false\n'
  sleep 1.5
  r=$(gui send '{"command":"raise"}')
  check "with raise = false, raise asks for attention" "$r" '.raised == false'
  shot dark "the src/lib.rs diff in the dark theme: dark background, light text, readable red and green rows"
  settings_light
  sleep 1.5
  r=$(gui send '{"command":"raise"}')
  check "raise is back on" "$r" '.raised == true'
  shot light "the same diff in the light theme"
  settings 'theme = "light"\n[font]\ncode_size = 14\n'
  sleep 1.5
  focus
  key ctrl+comma
  sleep 1
  shot settings-tab "the settings tab: its sections listed at the left, Appearance marked; a bar beside Theme and Code font size, which has a Default button; Changed 4 beside the find box"
  settings_light
}

scenario_session() {
  local r
  # Each `send` is a connection of its own, so the window is the session's only while it runs.
  r=$(gui send "$(jq -nc --arg repo "$repo" '{command:"open", repo:$repo, path:"src/lib.rs"}')" \
    --session acceptance-repo)
  check "the session's open opens a view" "$r" '.outcome == "opened"'
  local title
  for _ in $(seq 50); do
    title=$(xdotool search --classname detente getwindowname | tail -1)
    [[ $title == *"(disconnected)"* ]] && break
    sleep 0.2
  done
  check "the window is titled with the session" "\"$title\"" \
    '. == "acceptance-repo (disconnected) - detente: src/lib.rs @ work tree"'
  shot disconnected "a bar above the panes: 'Agent session \"acceptance-repo\" disconnected; its next command reconnects this window.'"
  key ctrl+alt+m
  typed "Why is this public?"
  sleep 0.5
  reaches "the message box is in front" '.side.section == "messages"'
  shot message "the side panel's 'Message the agent' shows 'src/lib.rs:1', the note box with 'Why is this public?', and Send and Cancel"
  key ctrl+Return
  answers "get_messages returns the note and selection" '{"command":"get_messages"}' \
    '.messages[0].note == "Why is this public?" and .messages[0].selection.path == "src/lib.rs"'
}

scenario_agent() {
  local r window title
  title() { xdotool search --classname detente getwindowname | tail -1; }
  # Each `detente agent` call is a process of its own; the named session keeps its window.
  r=$(gui cli agent --session acceptance-agent open \
    "$(jq -nc --arg path "$repo/src/lib.rs" '{path:$path, start_line:9, end_line:12}')")
  check "agent open opens a view in a new window" "$r" '.outcome == "opened" and .view == 1'
  window=$(jq -r .window <<<"$r")
  r=$(gui cli agent --session acceptance-agent open "$(jq -nc --arg path "$repo/README.md" '{path:$path}')")
  check "the next call opens in the same window" "$r" \
    ".outcome == \"opened\" and .window == $window and .view == 2"
  r=$(gui cli agent --session acceptance-agent focus '{"view":1}')
  check "focus shows the first view" "$r" '.outcome == "layout" and .focused == 1'
  sleep 0.5
  check "the window stays the session's between calls" "\"$(title)\"" \
    '. == "acceptance-agent - detente: src/lib.rs @ work tree"'
  shot open "src/lib.rs with lines 9-12 highlighted, a README.md tab beside it, and no disconnected bar"
  r=$(gui cli agent --session acceptance-agent end)
  check "end ends the session's window" "$r" ".outcome == \"session\" and .window == $window"
  sleep 0.5
  check "the ended session's window is marked disconnected" "\"$(title)\"" \
    '. == "acceptance-agent (disconnected) - detente: src/lib.rs @ work tree"'
}

# Screens for the docs (docs/src), beside what they document: a question and findings over a
# diff, vim mode, and the conflict view. scripts/docs-shots.sh crops these.
scenario_docs() {
  local r q cr app
  r=$(gui send "$(jq -nc --arg repo "$repo" --arg base "$fork" --arg rev "$head" \
    '{command:"open_diff", repo:$repo, base:$base, rev:$rev}')")
  check "open_diff opens a view" "$r" '.outcome == "opened"'
  r=$(gui send "$(jq -nc --arg repo "$repo" '{command:"ask", question:{
    text: "Which **function** should change?",
    options: [
      {label: "f3", anchor: {repo:$repo, path:"src/lib.rs", lines:{start:11, end:13}}},
      {label: "f20", anchor: {repo:$repo, path:"src/lib.rs", lines:{start:79, end:81}}}
    ], free_text: true}}')")
  check "ask answers with a question id" "$r" '.outcome == "asked"'
  q=$(jq -r .question <<<"$r")
  sleep 0.5
  shot question "the diff with the question panel beside it: 'Which function should change?', options f3 and f20 with their places, a text box, Answer and Dismiss"
  gui send "{\"command\":\"cancel_question\",\"question\":$q}" >/dev/null
  r=$(gui send "$(jq -nc --arg repo "$repo" '{command:"add_findings", findings:[
    {severity:"low", title:"Name is vague", body:"`f20` says nothing.", repo:$repo, path:"src/lib.rs", lines:{start:79, end:81}},
    {severity:"high", title:"Overflow", body:"`x + 3` can **overflow**.", repo:$repo, path:"src/lib.rs", lines:{start:11, end:13}}
  ]}')")
  check "add_findings answers with both" "$r" '.outcome == "findings"'
  sleep 0.5
  shot findings "the diff with the findings panel beside it: Overflow (high) above Name is vague (low), and 'Tour the open findings'"
  # Vim mode: a visual line selection in a code view.
  settings 'theme = "light"\nvim = true\n'
  sleep 1.5
  r=$(gui send "$(jq -nc --arg repo "$repo" '{command:"open", repo:$repo, path:"src/lib.rs", lines:{start:9, end:12}}')")
  check "open shows the file" "$r" '.outcome == "opened"'
  focus
  key g g
  key 8 j
  key shift+v
  key j j
  sleep 0.5
  shot vim "a code view in vim mode: three lines selected from line 9, and a status line that says VISUAL LINE"
  settings_light
  # The conflict view: `detente` with no command in a repository with unmerged files.
  cr="$out/conflict-repo"
  mkdir -p "$cr"
  cgit() {
    GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 \
      git -c user.name=acceptance -c user.email=acceptance@example.com -C "$cr" "$@"
  }
  cgit init -q -b main
  printf 'fn greet(name: &str) -> String {\n    format!("hello {name}")\n}\n\nfn scale(x: u32) -> u32 {\n    x * 2\n}\n\nfn add(a: u32, b: u32) -> u32 {\n    a + b\n}\n' >"$cr/lib.rs"
  printf 'notes\n' >"$cr/notes.md"
  cgit add .
  cgit commit -qm start
  cgit checkout -q -b theirs
  sed -i 's/hello {name}/hello, {name}!/; s/fn scale(x: u32) -> u32/fn scale(x: u32) -> u64/; s/    a + b/    a.saturating_add(b)/' "$cr/lib.rs"
  cgit rm -q notes.md
  cgit commit -qam theirs
  cgit checkout -q main
  sed -i 's/hello {name}/hi {name}/; s/fn scale(x: u32) -> u32/fn scale(x: u64) -> u32/; s/    a + b/    a.wrapping_add(b)/' "$cr/lib.rs"
  printf 'more notes\n' >>"$cr/notes.md"
  cgit commit -qam ours
  cgit merge theirs >/dev/null 2>&1 || true
  (
    cd "$cr"
    DETENTE_SOCKET="$GUI_STATE/conflicts.sock" \
    DETENTE_RECENT="$GUI_STATE/recent.json" \
      VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.json \
      VK_DRIVER_FILES=/usr/share/vulkan/icd.d/lvp_icd.json \
      "${CARGO_TARGET_DIR:-$root/target}/${GUI_PROFILE:-debug}/detente" >"$out/conflicts-app.log" 2>&1 &
    echo $! >"$out/conflicts.pid"
  )
  app=$(<"$out/conflicts.pid")
  sleep 4
  shot conflicts "the conflict view in a workspace tab ('4 conflicts in conflict-repo', notes.md counting as one, a merge icon), the file tree left of it listing lib.rs and notes.md, and the menu bar with Conflicts and no Review: lib.rs with three regions of ours, result, and theirs; two are conflicts (greet, add) and scale (type on one side, return type on the other) is also a conflict until the wand runs; in each conflict what a side changed from the base is filled, ours in green (hi, u64, .wrapping_add(b)) and theirs in blue (the comma and !, u64, .saturating_add(b)); each '(unresolved)' result has Ours, Theirs, and Both buttons at its top right; the file list ends with notes.md, a warning icon, and Ours and Theirs buttons (changed on our side, deleted on theirs)"
  focus
  key ctrl+shift+m
  sleep 1
  shot wand "after the magic wand: the scale region is settled (u64 in the parameter and u64 in the return type), the other two are still open"
  key alt+shift+b
  sleep 0.5
  shot base "the toolbar's Base is selected and a Base column is left of Ours: the base's lines (hello {name}, u32 -> u32, a + b) numbered 1 to 11, its conflict rows a lighter red than the sides'"
  key alt+shift+b
  key ctrl+f
  typed "add"
  sleep 1
  shot conflict-find "a find bar under the toolbar holding 'add', '1 of N' and arrows beside it, and each 'add' in the columns filled, over the green and blue of what a side changed too, the match gone to stronger than the others"
  key Escape
  key Return
  sleep 1
  shot result-editor "the result editor below the regions, on the greet conflict's ours (hi {name}), numbered 2 as the file's line is, a status line with the cursor position, and no file header"
  key Escape
  key shift+Return
  sleep 1
  shot result-whole "the whole result of lib.rs in an editor in the regions' place, its lines numbered from 1: 'Whole result' with its keys over it, the greet and add conflicts between numbered markers (ours, conflict 1; theirs, conflict 2), scale merged, the cursor on line 2, the first marker, and the toolbar's file button selected"
  kill "$app" 2>/dev/null || true
}

all=(open diff staging graph pull list question tour findings patch tests settings session agent docs)
wanted=("$@")
[ ${#wanted[@]} -gt 0 ] || wanted=("${all[@]}")

for tool in Xvfb xdpyinfo xdotool scrot convert jq; do
  command -v "$tool" >/dev/null || {
    echo "missing $tool: see .claude/skills/gui/SKILL.md" >&2
    exit 1
  }
done
cargo build -q -p detente
make_repo

# The suite's own display, so windows (1400x860) fit and nothing else draws on it.
if xdpyinfo >/dev/null 2>&1; then
  echo "display $DISPLAY is in use; set ACCEPTANCE_DISPLAY to a free one" >&2
  exit 1
fi
Xvfb "$DISPLAY" -screen 0 1600x1000x24 -nolisten tcp >"$out/xvfb.log" 2>&1 &
xvfb=$!
trap 'gui stop >/dev/null 2>&1 || true; kill $xvfb 2>/dev/null || true' EXIT
for _ in $(seq 50); do xdpyinfo >/dev/null 2>&1 && break; sleep 0.1; done

for scenario in "${wanted[@]}"; do
  if ! declare -F "scenario_$scenario" >/dev/null; then
    echo "unknown scenario $scenario (have: ${all[*]})" >&2
    exit 2
  fi
  echo "$scenario"
  printf '\n## %s\n\n' "$scenario" >>"$report"
  gui start >/dev/null
  "scenario_$scenario" || { echo "  FAILED: $scenario stopped early"; failed=1; }
  if [ -e "$GUI_STATE/opened.log" ]; then
    echo "  FAILED: $scenario opened a browser at $(<"$GUI_STATE/opened.log")"
    failed=1
  fi
  cp "$GUI_STATE/app.log" "$out/$scenario.log"
  gui stop >/dev/null
  # What one scenario hides or resizes is not the next one's.
  rm -f "$GUI_STATE/layout.json" "$GUI_STATE/unsent.json"
done

echo
echo "screenshots: see $report for what each should show"
exit $failed
