#!/bin/sh
# AI tools are tools: no commit or pull request gives one credit.
#   no-ai-credit.sh strip <message file>     take the credit lines out (git's commit-msg hook)
#   no-ai-credit.sh check <base> <head>      fail if a commit, or $PR_BODY, has one (CI)
#   no-ai-credit.sh install                  put the hook in this clone and all its worktrees
set -eu
ai='(claude|anthropic|cursor|copilot|codex|openai|chatgpt|gemini|antigravity|grok)'
credit="^[^[:alnum:]]*((co-authored-by|assisted-by|generated-by|claude-session):.*$ai|(generated|made|written|created) (with|by) \\[?$ai( [[:alnum:].-]+){0,3}\\]?(\\(.*\\))?[.!]?[[:space:]]*\$|https://claude\\.ai/code)"

case "${1:-}" in
strip)
    grep -Eiq "$credit" "$2" || exit 0
    left=$(mktemp); grep -Eiv "$credit" "$2" > "$left" || :
    cat "$left" > "$2"; rm -f "$left"
    echo "Took an AI credit out of the commit message." >&2 ;;
check)
    bad=0
    for c in $(git rev-list "$2..$3"); do
        if git log -1 --format=%B "$c" | grep -Ei "$credit" ||
            git log -1 --format='%an <%ae>%n%cn <%ce>' "$c" | grep -Ei "(noreply@anthropic\\.com|cursoragent@|^(claude|cursor agent|copilot|codex)( |\$))"; then
            echo "  in commit $(git log -1 --format='%h %s' "$c")"; bad=1
        fi
    done
    if printf '%s\n' "${PR_BODY:-}" | grep -Ei "$credit"; then echo "  in the pull request's description"; bad=1; fi
    [ $bad = 0 ] && echo "No AI credit." || { echo "Take these lines out: AI tools get no credit here."; exit 1; } ;;
install)
    hook=$(git rev-parse --path-format=absolute --git-common-dir)/hooks/commit-msg
    if [ -e "$hook" ] && ! grep -q no-ai-credit "$hook"; then echo "$hook is already something else" >&2; exit 1; fi
    # A copy, so it also works in worktrees whose branch doesn't have this file
    { sed '/^case /,$d' "$0"; echo 'set -- strip "$1"'; sed -n '/^case /,$p' "$0"; } > "$hook"
    chmod +x "$hook"; echo "Installed $hook" ;;
*) sed -n '2,5p' "$0" >&2; exit 2 ;;
esac
