#!/usr/bin/env bash
# Plants one made-up leak of each kind in a throwaway repository and checks that the hooks stop it
# before it is committed or pushed, and that a clean change goes through. Every leak is put together
# at run time, so this file holds none.
set -uo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export HOME="$work/home" GIT_CONFIG_NOSYSTEM=1
mkdir -p "$HOME"
printf 'zanzibarton\n' > "$work/denylist"
export EKIFO_DENYLIST="$work/denylist"
unset PERSONAL_DENYLIST
git init -q --bare "$work/remote.git"
git init -q -b main "$work/repo"
cd "$work/repo" || exit 2
git config user.name "Example Person"
git config user.email "person@example.com"
git remote add origin "$work/remote.git"
mkdir scripts && cp -r "$here"/scripts/* scripts/
git add -A && git -c core.hooksPath=/dev/null commit -qm "Add the checks" && git push -q origin main
bash scripts/install-hooks.sh > /dev/null
failures=0
check() { # what, expected (blocked|allowed), exit status
    local got=allowed
    [ "$3" -eq 0 ] || got=blocked
    if [ "$got" = "$2" ]; then echo "ok    $1: $got"; else echo "WRONG $1: $got, expected $2"; failures=$((failures + 1)); fi
}
commit_file() { # name, content, expected, what
    printf '%s\n' "$2" > "$1"
    git add -f -- "$1"
    git commit -qm "Change a file" > "$work/out" 2>&1
    check "$4" "$3" $?
    if grep -qiF -- "zanzibarton" "$work/out"; then echo "WRONG $4: the output repeats the private word"; failures=$((failures + 1)); fi
    git reset -q --hard origin/main
    git clean -qfd
}
dot=.
commit_file a.txt "Nothing to see" allowed "a clean file"
commit_file a.txt "made by ZanzibarTon" blocked "a private word in another letter case"
commit_file zanzibarton.txt "x" blocked "a private word in a file name"
commit_file a.txt "/Users/""somebody/x" blocked "a home folder"
commit_file a.txt "jo@""corp${dot}io" blocked "an email address"
commit_file a.txt "write to someone@host${dot}invalid" allowed "an address on a reserved test domain"
commit_file a.txt "call +25""6 781 934265" blocked "a phone number with its country code"
commit_file a.txt "call 07""81 934 265" blocked "a local phone number"
commit_file a.txt "call 0700 000 000" allowed "a made-up phone number"
commit_file a.txt "gh""p_$(printf 'a%.0s' $(seq 36))" blocked "an access token"
commit_file records.csv "x" blocked "an exported table"

echo ok > b.txt && git add b.txt
git commit -qm "Thanks to Zanzibarton" > /dev/null 2>&1
check "a private word in a commit message" blocked $?
git commit -qm "Add b" > /dev/null 2>&1 && git push -q origin main > /dev/null 2>&1
check "a clean push" allowed $?

# Around the commit hook, then a push: the last moment at which stopping helps.
echo "zanzibarton" > c.txt && git add c.txt && git commit -qnm "Add c" && git rm -q c.txt && git commit -qnm "Take c away"
git push -q origin main > /dev/null 2>&1
check "a push whose older commit held a private word" blocked $?
git reset -q --hard origin/main
echo ok > d.txt && git add d.txt && git -c user.email="jo@""corp${dot}io" commit -qnm "Add d"
git push -q origin main > /dev/null 2>&1
check "a push with a real author address" blocked $?
git reset -q --hard origin/main
git push -q origin main:zanzibarton > /dev/null 2>&1
check "a private word in a branch name" blocked $?

[ "$failures" -eq 0 ] || { echo "$failures check(s) failed" >&2; exit 1; }
